#include <stdint.h>
#include "memory.h"
#include "paging.h"
#include "cpu.h"
#include "lapic.h"
#include "smp.h"
#include "spinlock.h"
#include "debug.h"

#define PAGE_SIZE 4096u
#define PAE_ROOT_ENTRIES 4u
#define PAE_PD_ENTRIES 512u
#define PAE_PT_ENTRIES 512u
#define IDENTITY_PT_COUNT 128u
#define KERNEL_MMIO_BASE 0xF0000000u
#define KERNEL_MMIO_PD_INDEX ((KERNEL_MMIO_BASE >> 21) & 0x1FFu)
/*
 * 0xF0000000..0xFFFFFFFF is 256 MiB. Each page-directory entry covers
 * 2 MiB, so 128 page tables cover this reserved virtual window.
 */
#define KERNEL_MMIO_PT_COUNT 128u
#define USER_LIMIT 0xC0000000u
#define PROCESS_PAGING_PAGES 5u /* PDPT + four page-directory pages */

#define PTE_PRESENT 0x1ULL
#define PTE_WRITABLE 0x2ULL
#define PTE_ACCESSED 0x20ULL
#define PTE_DIRTY 0x40ULL
#define PTE_USER 0x4ULL
#define PDE_PAGE_SIZE 0x80ULL /* PAE 2 MiB page-directory entry */
#define PTE_COW 0x200ULL
#define PTE_KERNEL_FORBIDDEN_FLAGS (PTE_USER | PTE_COW)
#define PTE_EXECUTABLE ((uint64_t)PAGING_USER_EXECUTABLE)
#define PTE_FLAGS_MASK 0x61FULL
#define PTE_NX (1ULL << 63)
#define PTE_ADDR_MASK 0x000FFFFFFFFFF000ULL

/*
 * LionOS is still a 32-bit protected-mode kernel, but PAE lets the kernel
 * address physical memory above 4 GiB. This matters for modern UEFI/GOP
 * framebuffers, which are commonly placed above the 32-bit physical range.
 *
 * The normal kernel identity map remains 0..256 MiB so existing 32-bit
 * physical allocations stay unchanged. The F0000000..FFFFFFFF virtual range
 * is reserved for MMIO/framebuffer mappings and can point anywhere in the
 * 64-bit physical address space supported by PAE.
 */
static uint64_t page_root[PAE_ROOT_ENTRIES] __attribute__((aligned(4096)));
static uint64_t kernel_pd[PAE_ROOT_ENTRIES][PAE_PD_ENTRIES] __attribute__((aligned(4096)));
static uint64_t identity_pt[IDENTITY_PT_COUNT][PAE_PT_ENTRIES] __attribute__((aligned(4096)));
static uint64_t kernel_mmio_pt[KERNEL_MMIO_PT_COUNT][PAE_PT_ENTRIES] __attribute__((aligned(4096)));
static uint32_t current_directory[LIONOS_MAX_CPUS];
#define LIONOS_TLB_IPI_VECTOR 49u
static struct spinlock kernel_map_lock;
static volatile uint32_t shootdown_address;
static volatile uint32_t shootdown_pages;
static volatile uint32_t shootdown_acks;
/*
 * Keep the temporary high-memory window separate from device mappings:
 * xHCI MMIO: 0xF1000000..0xF10FFFFF
 * high-memory window: 0xF2000000..0xF3FFFFFF
 * framebuffer: starts at 0xF4000000
 * Intel GPU MMIO: starts at 0xF8000000
 */
#define HIGH_MAP_BASE 0xF2000000u
#define HIGH_MAP_PAGES 0x2000u /* 32 MiB; ends immediately before framebuffer space. */
#define HIGH_MAP_END (HIGH_MAP_BASE + HIGH_MAP_PAGES * PAGE_SIZE)
static uint32_t high_map_bitmap[HIGH_MAP_PAGES/32u];
static uint32_t high_map_unmapping_bitmap[HIGH_MAP_PAGES/32u];
static uint64_t high_map_physical[HIGH_MAP_PAGES];
static struct spinlock high_map_lock;
static uint32_t *current_directory_slot(void){uint32_t cpu=cpu_current_index();return &current_directory[cpu<LIONOS_MAX_CPUS?cpu:0u];}

static uint64_t *pdpt_ptr(uint32_t physical) {
    return (uint64_t *)(uintptr_t)physical;
}

static uint64_t *pd_ptr(uint32_t physical, uint32_t pdpt_index) {
    uint64_t *root = pdpt_ptr(physical);
    return (uint64_t *)(uintptr_t)(root[pdpt_index] & PTE_ADDR_MASK);
}

static uint64_t *pt_ptr(uint64_t entry) {
    return (uint64_t *)(uintptr_t)(entry & PTE_ADDR_MASK);
}

static void pte_store_atomic(volatile uint64_t *entry,uint64_t value){
    uint32_t low=(uint32_t)value;
    uint32_t high=(uint32_t)(value>>32);
    __asm__ volatile(
        "1: movl (%1), %%eax\n"
        "movl 4(%1), %%edx\n"
        "lock; cmpxchg8b (%1)\n"
        "jnz 1b\n"
        : "+m"(*entry)
        : "r"(entry), "b"(low), "c"(high)
        : "eax","edx","memory","cc");
}

static int pte_compare_exchange(volatile uint64_t *entry,
                                uint64_t expected, uint64_t desired)
{
    uint32_t expected_low = (uint32_t)expected;
    uint32_t expected_high = (uint32_t)(expected >> 32);
    uint32_t desired_low = (uint32_t)desired;
    uint32_t desired_high = (uint32_t)(desired >> 32);
    uint8_t exchanged;

    __asm__ volatile(
        "lock; cmpxchg8b %1\n"
        "sete %0"
        : "=q"(exchanged), "+m"(*entry),
          "+a"(expected_low), "+d"(expected_high)
        : "b"(desired_low), "c"(desired_high)
        : "memory", "cc");
    return exchanged != 0u;
}

/*
 * Atomically read a PAE entry on 32-bit x86. A failed cmpxchg8b returns
 * the observed 64-bit value in EDX:EAX without modifying the entry.
 */
static uint64_t pte_load_atomic(volatile uint64_t *entry)
{
    uint32_t low = 0u;
    uint32_t high = 0u;

    __asm__ volatile(
        "lock; cmpxchg8b %2"
        : "+a"(low), "+d"(high), "+m"(*entry)
        : "b"(0u), "c"(0u)
        : "memory", "cc");
    return ((uint64_t)high << 32) | low;
}

static uint64_t user_pte_value(uint32_t physical_address,uint32_t flags){
    uint64_t value=((uint64_t)physical_address&PTE_ADDR_MASK)|
                   ((uint64_t)flags&PTE_FLAGS_MASK)|PTE_PRESENT|PTE_USER;
    if(cpu_nx_enabled()&&!(flags&PTE_EXECUTABLE))value|=PTE_NX;
    return value;
}

static void zero_words(uint64_t *buffer, uint32_t count) {
    for (uint32_t i = 0; i < count; ++i) buffer[i] = 0;
}

static void enable_pae_paging(void) {
    uint32_t cr4;
    __asm__ volatile ("mov %%cr4, %0" : "=r"(cr4));
    cr4 |= 0x20u; /* CR4.PAE */
    __asm__ volatile ("mov %0, %%cr4" : : "r"(cr4) : "memory");

    __asm__ volatile ("mov %0, %%cr3" : : "r"(*current_directory_slot()) : "memory");

    uint32_t cr0;
    __asm__ volatile ("mov %%cr0, %0" : "=r"(cr0));
    cr0 |= 0x80010000u; /* CR0.PG | CR0.WP: kernel cannot bypass user read-only/COW pages. */
    __asm__ volatile ("mov %0, %%cr0" : : "r"(cr0) : "memory");
}

void paging_init(void) {
    spinlock_init(&kernel_map_lock);
    shootdown_address=0u;
    shootdown_pages=0u;
    shootdown_acks=0u;
    for(uint32_t i=0u;i<HIGH_MAP_PAGES/32u;++i){high_map_bitmap[i]=0u;high_map_unmapping_bitmap[i]=0u;}
    for(uint32_t i=0u;i<HIGH_MAP_PAGES;++i)high_map_physical[i]=0u;
    spinlock_init(&high_map_lock);
    zero_words(page_root, PAE_ROOT_ENTRIES);
    for (uint32_t i = 0; i < PAE_ROOT_ENTRIES; ++i)
        zero_words(kernel_pd[i], PAE_PD_ENTRIES);
    for (uint32_t i = 0; i < IDENTITY_PT_COUNT; ++i)
        zero_words(identity_pt[i], PAE_PT_ENTRIES);
    for (uint32_t i = 0; i < KERNEL_MMIO_PT_COUNT; ++i)
        zero_words(kernel_mmio_pt[i], PAE_PT_ENTRIES);

    /* Identity-map the low 256 MiB with 4 KiB pages. */
    for (uint32_t table = 0; table < IDENTITY_PT_COUNT; ++table) {
        for (uint32_t page = 0; page < PAE_PT_ENTRIES; ++page) {
            uint64_t physical = ((uint64_t)table * PAE_PT_ENTRIES + page) * PAGE_SIZE;
            identity_pt[table][page] = physical | PTE_PRESENT | PTE_WRITABLE;
        }
        kernel_pd[0][table] =
            ((uint64_t)(uintptr_t)identity_pt[table] & PTE_ADDR_MASK) |
            PTE_PRESENT | PTE_WRITABLE;
    }

    /*
     * Map the F0000000..FFFFFFFF virtual range for MMIO/framebuffers.
     * This reserves 256 MiB = 128 page-directory entries for framebuffer and MMIO mappings.
     */
    for (uint32_t table = 0; table < KERNEL_MMIO_PT_COUNT; ++table) {
        kernel_pd[3][KERNEL_MMIO_PD_INDEX + table] =
            ((uint64_t)(uintptr_t)kernel_mmio_pt[table] & PTE_ADDR_MASK) |
            PTE_PRESENT | PTE_WRITABLE;
    }

    page_root[0] = ((uint64_t)(uintptr_t)kernel_pd[0] & PTE_ADDR_MASK) | PTE_PRESENT;
    page_root[1] = ((uint64_t)(uintptr_t)kernel_pd[1] & PTE_ADDR_MASK) | PTE_PRESENT;
    page_root[2] = ((uint64_t)(uintptr_t)kernel_pd[2] & PTE_ADDR_MASK) | PTE_PRESENT;
    page_root[3] = ((uint64_t)(uintptr_t)kernel_pd[3] & PTE_ADDR_MASK) | PTE_PRESENT;

    current_directory[0] = (uint32_t)(uintptr_t)page_root;
    enable_pae_paging();
}

uint32_t paging_kernel_directory(void) {
    return (uint32_t)(uintptr_t)page_root;
}

void paging_tlb_shootdown_interrupt(void) {
    uint32_t address = __atomic_load_n(&shootdown_address, __ATOMIC_ACQUIRE);
    uint32_t pages = __atomic_load_n(&shootdown_pages, __ATOMIC_ACQUIRE);

    for (uint32_t i = 0u; i < pages; ++i) {
        uint32_t current = address + i * PAGE_SIZE;
        __asm__ volatile ("invlpg (%0)" : : "r"(current) : "memory");
    }
    __atomic_add_fetch(&shootdown_acks, 1u, __ATOMIC_RELEASE);
    lapic_eoi();
}

static void paging_kernel_tlb_shootdown_range(uint32_t address, uint32_t pages) {
    uint32_t self=cpu_current_index();
    uint32_t targets=0u;
    for(uint32_t i=0u;i<cpu_count_hint()&&i<LIONOS_MAX_CPUS;++i){
        const struct cpu_info *info=cpu_get(i);
        if(i!=self&&info&&info->online&&info->apic_id<=0xFFu)++targets;
    }
    if(!targets)return;
    __atomic_store_n(&shootdown_acks, 0u, __ATOMIC_RELAXED);
    __atomic_store_n(&shootdown_pages, pages, __ATOMIC_RELAXED);
    __atomic_store_n(&shootdown_address, address, __ATOMIC_RELEASE);
    for(uint32_t i=0u;i<cpu_count_hint()&&i<LIONOS_MAX_CPUS;++i){
        const struct cpu_info *info=cpu_get(i);
        if(i!=self&&info&&info->online&&info->apic_id<=0xFFu)
            lapic_send_ipi(info->apic_id,LIONOS_TLB_IPI_VECTOR);
    }
    /* A stale translation is unsafe to reuse; do not return until every online
       target has acknowledged the invalidation. */
    while(__atomic_load_n(&shootdown_acks,__ATOMIC_ACQUIRE)<targets)
        __asm__ volatile("pause" ::: "memory");
    debug_write("LIONOS:TLB-SHOOTDOWN-ACKED\n");
}

int paging_map_kernel_page(uint32_t virtual_address, uint64_t physical_address, uint32_t flags) {
    /* Kernel mappings must never be user-accessible or marked copy-on-write. */
    if ((flags & PTE_KERNEL_FORBIDDEN_FLAGS) != 0u)
        return -1;
    /* Reject addresses beyond the PAE PTE address field instead of silently truncating them. */
    if ((virtual_address & (PAGE_SIZE - 1u)) ||
        (physical_address & (PAGE_SIZE - 1u)) ||
        (physical_address & ~PTE_ADDR_MASK)) return -1;
    if (virtual_address < KERNEL_MMIO_BASE ||
        (virtual_address >= HIGH_MAP_BASE && virtual_address < HIGH_MAP_END))
        return -1;
    /* Kernel-wide MMIO mappings are serialized by a BSP-owned IPI transaction. */
    if (cpu_current_index() != 0u) return -1;

    uint32_t pdpt_index = virtual_address >> 30;
    uint32_t pd_index = (virtual_address >> 21) & 0x1FFu;
    uint32_t pt_index = (virtual_address >> 12) & 0x1FFu;
    if (pdpt_index != 3u || pd_index < KERNEL_MMIO_PD_INDEX) return -1;

    uint32_t mmio_index = pd_index - KERNEL_MMIO_PD_INDEX;
    if (mmio_index >= KERNEL_MMIO_PT_COUNT) return -1;

    uint32_t irq=spinlock_irqsave_acquire(&kernel_map_lock);
    uint64_t *table = kernel_mmio_pt[mmio_index];
    pte_store_atomic(&table[pt_index],(physical_address & PTE_ADDR_MASK) |
                      ((uint64_t)flags & PTE_FLAGS_MASK) |
                      PTE_PRESENT);
    __asm__ volatile ("invlpg (%0)" : : "r"(virtual_address) : "memory");
    paging_kernel_tlb_shootdown_range(virtual_address, 1u);
    spinlock_irqrestore_release(&kernel_map_lock,irq);
    return 0;
}

static int paging_kernel_range_valid(uint32_t virtual_address,
                                       uint64_t physical_address,
                                       uint32_t size,
                                       uint32_t flags)
{
    uint64_t virtual_end;
    uint64_t physical_end;

    if (size == 0u ||
        (flags & PTE_KERNEL_FORBIDDEN_FLAGS) != 0u ||
        (virtual_address & (PAGE_SIZE - 1u)) != 0u ||
        (physical_address & (PAGE_SIZE - 1u)) != 0u ||
        (size & (PAGE_SIZE - 1u)) != 0u)
        return 0;

    virtual_end = (uint64_t)virtual_address + size;
    if (virtual_address < KERNEL_MMIO_BASE ||
        virtual_end > 0x100000000ULL ||
        (virtual_address >> 30) != 3u)
        return 0;

    if (((virtual_address >> 21) & 0x1FFu) < KERNEL_MMIO_PD_INDEX)
        return 0;

    /* The temporary high-RAM window is owned exclusively by the pin/map API. */
    if ((uint64_t)virtual_address < (uint64_t)HIGH_MAP_END &&
        virtual_end > (uint64_t)HIGH_MAP_BASE)
        return 0;

    physical_end = physical_address + size;
    if (physical_end < physical_address ||
        physical_end > (PTE_ADDR_MASK + PAGE_SIZE))
        return 0;

    return 1;
}

int paging_kernel_range_selftest(void)
{
    if (!paging_kernel_range_valid(0xF8000000u, 0x0000006202000000ULL,
                                   0x01000000u, 0x1Au) ||
        paging_kernel_range_valid(0xF8000000u, 0x0000006202000000ULL, 0u, 0x1Au) ||
        paging_kernel_range_valid(0xF8000001u, 0x0000006202000000ULL, PAGE_SIZE, 0x1Au) ||
        paging_kernel_range_valid(0xF8000000u, 0x0000006202000001ULL, PAGE_SIZE, 0x1Au) ||
        paging_kernel_range_valid(0xF8000000u, 0x0000006202000000ULL, PAGE_SIZE + 1u, 0x1Au) ||
        paging_kernel_range_valid(0xEFFFFFFFu, 0x0000006202000000ULL, PAGE_SIZE, 0x1Au) ||
        paging_kernel_range_valid(0xFFFFF000u, 0x0000006202000000ULL, 2u * PAGE_SIZE, 0x1Au) ||
        paging_kernel_range_valid(0xF8000000u, 0x0010000000000000ULL, PAGE_SIZE, 0x1Au) ||
        paging_kernel_range_valid(0xF8000000u, UINT64_MAX - PAGE_SIZE + 1u,
                                  2u * PAGE_SIZE, 0x1Au) ||
        paging_kernel_range_valid(0xF8000000u, 0x0000006202000000ULL,
                                  PAGE_SIZE, (uint32_t)PTE_USER) ||
        paging_kernel_range_valid(0xF8000000u, 0x0000006202000000ULL,
                                  PAGE_SIZE, (uint32_t)PTE_COW) ||
        paging_kernel_range_valid(HIGH_MAP_BASE, 0x0000006202000000ULL,
                                  PAGE_SIZE, 0x2u) ||
        paging_kernel_range_valid(HIGH_MAP_BASE - PAGE_SIZE,
                                  0x0000006202000000ULL,
                                  2u * PAGE_SIZE, 0x2u))
        return -1;
    return 0;
}

int paging_map_kernel_range(uint32_t virtual_address, uint64_t physical_address,
                            uint32_t size, uint32_t flags)
{
    uint32_t pages;
    uint32_t irq;

    if (!paging_kernel_range_valid(virtual_address, physical_address, size, flags) ||
        cpu_current_index() != 0u)
        return -1;

    pages = size / PAGE_SIZE;
    irq = spinlock_irqsave_acquire(&kernel_map_lock);

    /*
     * Preflight the complete range before changing any PTE. A collision
     * therefore leaves every page in the requested range untouched.
     * Kernel mappings are BSP-owned, and the lock excludes other map writers.
     */
    for (uint32_t i = 0u; i < pages; ++i) {
        uint32_t current = virtual_address + i * PAGE_SIZE;
        uint32_t pd_index = (current >> 21) & 0x1FFu;
        uint32_t pt_index = (current >> 12) & 0x1FFu;
        uint32_t mmio_index = pd_index - KERNEL_MMIO_PD_INDEX;
        if (mmio_index >= KERNEL_MMIO_PT_COUNT ||
            kernel_mmio_pt[mmio_index][pt_index] != 0u) {
            spinlock_irqrestore_release(&kernel_map_lock, irq);
            return -1;
        }
    }

    for (uint32_t i = 0u; i < pages; ++i) {
        uint32_t current = virtual_address + i * PAGE_SIZE;
        uint64_t physical = physical_address + (uint64_t)i * PAGE_SIZE;
        uint32_t pd_index = (current >> 21) & 0x1FFu;
        uint32_t pt_index = (current >> 12) & 0x1FFu;
        uint32_t mmio_index = pd_index - KERNEL_MMIO_PD_INDEX;

        pte_store_atomic(&kernel_mmio_pt[mmio_index][pt_index],
                         (physical & PTE_ADDR_MASK) |
                         ((uint64_t)flags & PTE_FLAGS_MASK) |
                         PTE_PRESENT);
        __asm__ volatile ("invlpg (%0)" : : "r"(current) : "memory");
    }

    /* One IPI transaction invalidates the whole newly populated range. */
    paging_kernel_tlb_shootdown_range(virtual_address, pages);
    spinlock_irqrestore_release(&kernel_map_lock, irq);
    return 0;
}

static int paging_map_high_window_page(uint32_t virtual_address,
                                         uint64_t physical_address,
                                         uint32_t flags)
{
    uint32_t pd_index;
    uint32_t pt_index;
    uint32_t mmio_index;
    uint32_t irq;

    if (virtual_address < HIGH_MAP_BASE || virtual_address >= HIGH_MAP_END ||
        (virtual_address & (PAGE_SIZE - 1u)) != 0u ||
        physical_address < 0x10000000ULL ||
        (flags & PTE_COW) != 0u ||
        (physical_address & (PAGE_SIZE - 1u)) != 0u ||
        (physical_address & ~PTE_ADDR_MASK) != 0u ||
        (flags & PTE_KERNEL_FORBIDDEN_FLAGS) != 0u ||
        cpu_current_index() != 0u)
        return -1;

    pd_index = (virtual_address >> 21) & 0x1FFu;
    pt_index = (virtual_address >> 12) & 0x1FFu;
    if (pd_index < KERNEL_MMIO_PD_INDEX)
        return -1;
    mmio_index = pd_index - KERNEL_MMIO_PD_INDEX;
    if (mmio_index >= KERNEL_MMIO_PT_COUNT)
        return -1;

    irq = spinlock_irqsave_acquire(&kernel_map_lock);
    /*
     * A high-map slot is reserved by its owner before this point. Refuse
     * stale or foreign PTEs rather than replacing a mapping whose lifetime
     * is not covered by this physical page's pin record.
     */
    if (kernel_mmio_pt[mmio_index][pt_index] != 0u) {
        spinlock_irqrestore_release(&kernel_map_lock, irq);
        return -1;
    }

    pte_store_atomic(&kernel_mmio_pt[mmio_index][pt_index],
                     (physical_address & PTE_ADDR_MASK) |
                     ((uint64_t)flags & PTE_FLAGS_MASK) |
                     PTE_PRESENT);
    __asm__ volatile ("invlpg (%0)" : : "r"(virtual_address) : "memory");
    paging_kernel_tlb_shootdown_range(virtual_address, 1u);
    spinlock_irqrestore_release(&kernel_map_lock, irq);
    return 0;
}

int paging_map_high_page(uint64_t physical_address,uint32_t flags,uint32_t *virtual_address){
    if(!virtual_address||(physical_address&(PAGE_SIZE-1u))||
       physical_address<0x10000000ULL||(physical_address&~PTE_ADDR_MASK)||
       cpu_current_index()!=0u)return -1;

    /* Pin before reserving a virtual slot to close the PMM/free race. */
    if(memory_high_page_pin(physical_address)!=0)return -1;

    uint32_t irq=spinlock_irqsave_acquire(&high_map_lock);
    uint32_t slot=HIGH_MAP_PAGES;
    for(uint32_t i=0u;i<HIGH_MAP_PAGES;++i){
        if(!(high_map_bitmap[i>>5]&(1u<<(i&31u)))){
            slot=i;
            break;
        }
    }
    if(slot==HIGH_MAP_PAGES){
        spinlock_irqrestore_release(&high_map_lock,irq);
        (void)memory_high_page_unpin(physical_address);
        return -1;
    }
    high_map_bitmap[slot>>5]|=1u<<(slot&31u);
    high_map_physical[slot]=physical_address;
    spinlock_irqrestore_release(&high_map_lock,irq);

    uint32_t address=HIGH_MAP_BASE+slot*PAGE_SIZE;
    if(paging_map_high_window_page(address,physical_address,flags)!=0){
        irq=spinlock_irqsave_acquire(&high_map_lock);
        high_map_bitmap[slot>>5]&=~(1u<<(slot&31u));
        high_map_physical[slot]=0u;
        spinlock_irqrestore_release(&high_map_lock,irq);
        (void)memory_high_page_unpin(physical_address);
        return -1;
    }
    *virtual_address=address;
    return 0;
}

int paging_unmap_high_page(uint32_t virtual_address){
    if(virtual_address<HIGH_MAP_BASE||
       virtual_address>=HIGH_MAP_BASE+HIGH_MAP_PAGES*PAGE_SIZE||
       (virtual_address&(PAGE_SIZE-1u))||cpu_current_index()!=0u)return -1;

    uint32_t slot=(virtual_address-HIGH_MAP_BASE)/PAGE_SIZE;
    uint32_t irq=spinlock_irqsave_acquire(&high_map_lock);
    uint32_t mask=1u<<(slot&31u);
    if(!(high_map_bitmap[slot>>5]&mask)||
       (high_map_unmapping_bitmap[slot>>5]&mask)){
        spinlock_irqrestore_release(&high_map_lock,irq);
        return -1;
    }
    high_map_unmapping_bitmap[slot>>5]|=mask;
    uint64_t physical_address=high_map_physical[slot];
    spinlock_irqrestore_release(&high_map_lock,irq);

    uint32_t map_irq=spinlock_irqsave_acquire(&kernel_map_lock);
    uint32_t pd_index=(virtual_address>>21)&0x1FFu;
    uint32_t pt_index=(virtual_address>>12)&0x1FFu;
    uint32_t mmio_index=pd_index-KERNEL_MMIO_PD_INDEX;
    if(mmio_index>=KERNEL_MMIO_PT_COUNT){
        spinlock_irqrestore_release(&kernel_map_lock,map_irq);
        irq=spinlock_irqsave_acquire(&high_map_lock);
        high_map_unmapping_bitmap[slot>>5]&=~mask;
        spinlock_irqrestore_release(&high_map_lock,irq);
        return -1;
    }

    pte_store_atomic(&kernel_mmio_pt[mmio_index][pt_index],0u);
    __asm__ volatile("invlpg (%0)"::"r"(virtual_address):"memory");
    paging_kernel_tlb_shootdown_range(virtual_address, 1u);
    spinlock_irqrestore_release(&kernel_map_lock,map_irq);

    /* Keep the slot busy until all CPUs have acknowledged TLB invalidation. */
    irq=spinlock_irqsave_acquire(&high_map_lock);
    if(!(high_map_bitmap[slot>>5]&mask)||
       !(high_map_unmapping_bitmap[slot>>5]&mask)||
       high_map_physical[slot]!=physical_address){
        spinlock_irqrestore_release(&high_map_lock,irq);
        debug_write("LIONOS:HIGH-MAP-SLOT-STATE-ERROR\\n");
        return -1;
    }
    high_map_bitmap[slot>>5]&=~mask;
    high_map_unmapping_bitmap[slot>>5]&=~mask;
    high_map_physical[slot]=0u;
    spinlock_irqrestore_release(&high_map_lock,irq);

    if(memory_high_page_unpin(physical_address)!=0){
        debug_write("LIONOS:HIGH-MAP-PAGE-UNPIN-ERROR\\n");
        return -1;
    }
    return 0;
}

/*
 * Exercise the complete temporary high-RAM mapping lifetime on the BSP.
 * A release requested while mapped must remain deferred until the mapping's
 * TLB shootdown has completed and its pin is dropped.
 *
 * Returns 1 when the firmware exposes no allocatable high RAM, 0 on success,
 * and -1 on a mapping, data-integrity, or allocator-accounting regression.
 */
int paging_high_mapping_selftest(void)
{
    const uint32_t pattern_a = 0x4C494F4Eu;
    const uint32_t pattern_b = 0x534D454Du;
    const uint32_t invalid_virtual_sentinel = 0xA55AA55Au;
    uint64_t physical_address = 0u;
    uint32_t virtual_address = invalid_virtual_sentinel;
    uint32_t initial_free_pages = memory_high_free_pages();
    uint32_t allocated = 0u;
    uint32_t mapped = 0u;
    uint32_t release_requested = 0u;
    int result = -1;

    if (cpu_current_index() != 0u)
        return -1;
    if (initial_free_pages == 0u)
        return 1;

    /* Invalid input must not publish a partially initialized virtual address. */
    if (paging_map_high_page(0x10000001ULL, PTE_WRITABLE,
                             &virtual_address) == 0 ||
        virtual_address != invalid_virtual_sentinel)
        return -1;

    if (page_alloc_high(&physical_address) != 0)
        return -1;
    allocated = 1u;

    if (paging_map_high_page(physical_address, PTE_WRITABLE,
                             &virtual_address) != 0)
        goto cleanup;
    mapped = 1u;

    volatile uint32_t *mapped_words =
        (volatile uint32_t *)(uintptr_t)virtual_address;
    mapped_words[0] = pattern_a;
    mapped_words[1] = ~pattern_a;
    if (mapped_words[0] != pattern_a ||
        mapped_words[1] != ~pattern_a)
        goto cleanup;

    /*
     * Request physical release while the mapping is live. The PMM must defer
     * reuse, and reject new pins, until unmap completes its TLB shootdown.
     */
    page_free_high(physical_address);
    release_requested = 1u;
    if (memory_high_page_is_allocated(physical_address) != 1)
        goto cleanup;
    if (memory_high_page_pin(physical_address) == 0) {
        (void)memory_high_page_unpin(physical_address);
        goto cleanup;
    }

    mapped_words[0] = pattern_b;
    mapped_words[1] = ~pattern_b;
    if (mapped_words[0] != pattern_b ||
        mapped_words[1] != ~pattern_b)
        goto cleanup;

    if (paging_unmap_high_page(virtual_address) != 0)
        goto cleanup;
    mapped = 0u;
    allocated = 0u; /* final unpin completed the pending release */

    if (memory_high_page_is_allocated(physical_address) != 0 ||
        memory_high_free_pages() != initial_free_pages)
        goto cleanup;

    result = 0;

cleanup:
    if (mapped && paging_unmap_high_page(virtual_address) == 0)
        mapped = 0u;
    if (allocated && !mapped) {
        if (release_requested)
            allocated = 0u;
        else {
            page_free_high(physical_address);
            allocated = 0u;
        }
    }
    if (mapped || allocated ||
        memory_high_free_pages() != initial_free_pages)
        return -1;
    return result;
}

uint32_t paging_create_address_space(void) {
    void *block = page_alloc_contiguous(PROCESS_PAGING_PAGES);
    if (!block) return 0;

    uint32_t base = (uint32_t)(uintptr_t)block;
    uint64_t *root = (uint64_t *)(uintptr_t)base;
    for (uint32_t i = 0; i < PROCESS_PAGING_PAGES * PAGE_SIZE / sizeof(uint64_t); ++i)
        root[i] = 0;

    for (uint32_t i = 0; i < PAE_ROOT_ENTRIES; ++i) {
        uint64_t *pd = (uint64_t *)(uintptr_t)(base + (i + 1u) * PAGE_SIZE);
        for (uint32_t j = 0; j < PAE_PD_ENTRIES; ++j)
            pd[j] = kernel_pd[i][j] & ~PTE_USER;
        root[i] = ((uint64_t)(uintptr_t)pd & PTE_ADDR_MASK) | PTE_PRESENT;
    }

    return base;
}

int paging_map_user_page_in(uint32_t pd_physical, uint32_t virtual_address,
                            uint32_t physical_address, uint32_t flags) {
    if (!pd_physical || pd_physical == paging_kernel_directory() ||
        (pd_physical & (PAGE_SIZE - 1u)) != 0u ||
        virtual_address >= USER_LIMIT ||
        (virtual_address & (PAGE_SIZE - 1u)) != 0u ||
        (physical_address & (PAGE_SIZE - 1u)) != 0u ||
        /* User mappings may reference only live low-memory allocations. */
        page_refcount((void *)(uintptr_t)physical_address) == 0u)
        return -1;

    uint32_t pdpt_index = virtual_address >> 30;
    uint32_t pd_index = (virtual_address >> 21) & 0x1FFu;
    uint32_t pt_index = (virtual_address >> 12) & 0x1FFu;

    uint64_t *directory = pd_ptr(pd_physical, pdpt_index);
    if (!directory) return -1;

    uint64_t pde = directory[pd_index];
    uint64_t *table;
    if (pde & PTE_PRESENT) {
        /*
         * Address spaces inherit supervisor-only kernel PDEs. Never replace
         * one with a user page table: doing so would discard the inherited
         * mapping from this address space.
         */
        if (!(pde & PTE_USER) || (pde & PDE_PAGE_SIZE))
            return -1;
        table = pt_ptr(pde);
    } else {
        /* A non-present but nonzero PDE may carry software-owned state. */
        if (pde != 0u)
            return -1;
        table = (uint64_t *)page_alloc();
        if (!table) return -1;
        zero_words(table, PAE_PT_ENTRIES);
        pte_store_atomic(&directory[pd_index],
            ((uint64_t)(uintptr_t)table & PTE_ADDR_MASK) |
            PTE_PRESENT | PTE_WRITABLE | PTE_USER);
    }

    /*
     * Mapping is an insert operation, not a replacement operation. Replacing
     * a live PTE here would silently orphan its physical-page reference and
     * break process ownership/COW accounting.
     */
    if (table[pt_index] != 0u)
        return -1;

    pte_store_atomic(&table[pt_index], user_pte_value(physical_address, flags));

    if (*current_directory_slot() == pd_physical)
        __asm__ volatile ("invlpg (%0)" : : "r"(virtual_address) : "memory");
    return 0;
}

int paging_user_mapping_selftest(void)
{
    const uint32_t user_va = 0x40000000u;
    const uint32_t supervisor_va = 0x00001000u;
    const uint32_t stale_pde_va = 0x40200000u;
    const uint32_t large_page_va = 0x40400000u;
    const uint32_t large_page_pt_index =
        (large_page_va >> 12) & (PAE_PT_ENTRIES - 1u);
    uint32_t pd_physical = 0u;
    uint32_t mapped_state = 0u;
    uint32_t large_page_installed = 0u;
    void *first_page = 0;
    void *second_page = 0;
    uint64_t *kernel_identity_directory;
    uint64_t *user_directory = 0;
    uint64_t *large_page_backing;
    uint64_t expected_kernel_pde;
    uint64_t large_page_pde;
    uint64_t large_page_test_pte;
    uint32_t physical = 0u;
    int result = -1;

    pd_physical = paging_create_address_space();
    if (!pd_physical) {
        /* High RAM may exist while the low contiguous paging pool is exhausted. */
        result = 2;
        goto cleanup;
    }

    first_page = page_alloc();
    second_page = page_alloc();
    if (!first_page || !second_page)
        goto cleanup;

    kernel_identity_directory = pd_ptr(pd_physical, 0u);
    user_directory = pd_ptr(pd_physical, 1u);
    if (!kernel_identity_directory || !user_directory)
        goto cleanup;
    expected_kernel_pde = kernel_pd[0][0] & ~PTE_USER;

    /* Neither the kernel root nor inherited supervisor PDEs may be modified. */
    if (paging_map_user_page_in(paging_kernel_directory(), user_va,
                                (uint32_t)(uintptr_t)first_page, 3u) == 0 ||
        kernel_identity_directory[0] != expected_kernel_pde ||
        paging_map_user_page_in(pd_physical, supervisor_va,
                                (uint32_t)(uintptr_t)first_page, 3u) == 0 ||
        kernel_identity_directory[0] != expected_kernel_pde)
        goto cleanup;

    /* Reject reserved, unallocated, and high-window pages as user backing. */
    if (paging_map_user_page_in(pd_physical, user_va, 0u, 3u) == 0 ||
        paging_map_user_page_in(pd_physical, user_va, PAGE_SIZE, 3u) == 0 ||
        paging_map_user_page_in(pd_physical, user_va, 0x10000000u, 3u) == 0)
        goto cleanup;

    /* Preserve non-present software state instead of treating it as an empty PDE. */
    user_directory[1] = PTE_COW;
    if (paging_map_user_page_in(pd_physical, stale_pde_va,
                                (uint32_t)(uintptr_t)first_page, 3u) == 0 ||
        user_directory[1] != PTE_COW)
        goto cleanup;
    user_directory[1] = 0u;

    if (paging_map_user_page_in(pd_physical, user_va,
                                (uint32_t)(uintptr_t)first_page, 3u) != 0)
        goto cleanup;
    mapped_state = 1u;

    if (paging_get_user_page(pd_physical, user_va, &physical, 0) != 0 ||
        physical != (uint32_t)(uintptr_t)first_page)
        goto cleanup;

    /* Duplicate insertion and mismatched unmap must leave the first PTE intact. */
    if (paging_map_user_page_in(pd_physical, user_va,
                                (uint32_t)(uintptr_t)second_page, 3u) == 0 ||
        paging_unmap_user_page_in(pd_physical, user_va,
                                  (uint32_t)(uintptr_t)second_page) == 0 ||
        paging_get_user_page(pd_physical, user_va, &physical, 0) != 0 ||
        physical != (uint32_t)(uintptr_t)first_page)
        goto cleanup;

    if (paging_unmap_user_page_in(pd_physical, user_va,
                                  (uint32_t)(uintptr_t)first_page) != 0)
        goto cleanup;
    mapped_state = 0u;
    if (paging_get_user_page(pd_physical, user_va, &physical, 0) == 0)
        goto cleanup;

    /* A cleared PTE can be inserted again without allocating another table. */
    if (paging_map_user_page_in(pd_physical, user_va,
                                (uint32_t)(uintptr_t)second_page, 3u) != 0)
        goto cleanup;
    mapped_state = 2u;
    if (paging_get_user_page(pd_physical, user_va, &physical, 0) != 0 ||
        physical != (uint32_t)(uintptr_t)second_page ||
        paging_unmap_user_page_in(pd_physical, user_va,
                                  (uint32_t)(uintptr_t)second_page) != 0)
        goto cleanup;
    mapped_state = 0u;

    /*
     * A synthetic PAE large-page PDE must never be followed as a page-table
     * pointer. The backing page is ordinary allocated RAM and is not mapped
     * into the active address space by this self-test.
     */
    if (user_directory[2] != 0u)
        goto cleanup;
    large_page_backing = (uint64_t *)second_page;
    large_page_backing[large_page_pt_index] = 0u;
    large_page_pde = ((uint64_t)(uintptr_t)second_page & PTE_ADDR_MASK) |
                     PTE_PRESENT | PTE_WRITABLE | PTE_USER | PDE_PAGE_SIZE;
    user_directory[2] = large_page_pde;
    large_page_installed = 1u;

    if (paging_map_user_page_in(pd_physical, large_page_va,
                                (uint32_t)(uintptr_t)first_page, 3u) == 0 ||
        large_page_backing[large_page_pt_index] != 0u ||
        user_directory[2] != large_page_pde)
        goto cleanup;

    large_page_test_pte = user_pte_value(
        (uint32_t)(uintptr_t)first_page, (uint32_t)PTE_COW);
    large_page_backing[large_page_pt_index] = large_page_test_pte;
    if (paging_get_user_page(pd_physical, large_page_va, &physical, 0) == 0 ||
        large_page_backing[large_page_pt_index] != large_page_test_pte ||
        user_directory[2] != large_page_pde)
        goto cleanup;

    if (paging_unmap_user_page_in(pd_physical, large_page_va,
                                  (uint32_t)(uintptr_t)first_page) == 0 ||
        large_page_backing[large_page_pt_index] != large_page_test_pte ||
        user_directory[2] != large_page_pde)
        goto cleanup;

    if (paging_set_user_page_flags(pd_physical, large_page_va, 3u) == 0 ||
        large_page_backing[large_page_pt_index] != large_page_test_pte ||
        user_directory[2] != large_page_pde)
        goto cleanup;

    if (paging_resolve_cow(pd_physical, large_page_va) == 0 ||
        large_page_backing[large_page_pt_index] != large_page_test_pte ||
        user_directory[2] != large_page_pde)
        goto cleanup;

    /* Keep the synthetic large-page PDE installed during destruction. */
    paging_destroy_address_space(pd_physical);
    pd_physical = 0u;
    large_page_installed = 0u;
    if (page_refcount(second_page) != 1u)
        goto cleanup;

    result = 0;

cleanup:
    if (pd_physical) {
        if (mapped_state == 1u)
            (void)paging_unmap_user_page_in(pd_physical, user_va,
                                            (uint32_t)(uintptr_t)first_page);
        else if (mapped_state == 2u)
            (void)paging_unmap_user_page_in(pd_physical, user_va,
                                            (uint32_t)(uintptr_t)second_page);
        if (large_page_installed && user_directory)
            user_directory[2] = 0u;
        paging_destroy_address_space(pd_physical);
    }
    if (first_page && page_refcount(first_page) != 0u)
        page_free(first_page);
    if (second_page && page_refcount(second_page) != 0u)
        page_free(second_page);
    return result;
}



/*
 * High user pages are backed by 64-bit physical addresses. The page-table
 * hierarchy itself remains low-memory/identity-mapped; only the leaf page
 * may reside in high RAM. Each installed leaf owns one PMM pin until unmap
 * or address-space destruction.
 */
int paging_map_user_high_page_in(uint32_t pd_physical, uint32_t virtual_address,
                                 uint64_t physical_address, uint32_t flags)
{
    if (!pd_physical || pd_physical == paging_kernel_directory() ||
        (pd_physical & (PAGE_SIZE - 1u)) != 0u ||
        virtual_address >= USER_LIMIT ||
        (virtual_address & (PAGE_SIZE - 1u)) != 0u ||
        physical_address < 0x10000000ULL ||
        (physical_address & (PAGE_SIZE - 1u)) != 0u ||
        (physical_address & ~PTE_ADDR_MASK) != 0u ||
        memory_high_page_is_allocated(physical_address) != 1)
        return -1;

    if (memory_high_page_pin(physical_address) != 0)
        return -1;

    uint32_t pdpt_index = virtual_address >> 30;
    uint32_t pd_index = (virtual_address >> 21) & 0x1FFu;
    uint32_t pt_index = (virtual_address >> 12) & 0x1FFu;
    uint64_t *directory = pd_ptr(pd_physical, pdpt_index);
    if (!directory) {
        (void)memory_high_page_unpin(physical_address);
        return -1;
    }

    uint64_t pde = directory[pd_index];
    uint64_t *table;
    if (pde & PTE_PRESENT) {
        if (!(pde & PTE_USER) || (pde & PDE_PAGE_SIZE)) {
            (void)memory_high_page_unpin(physical_address);
            return -1;
        }
        table = pt_ptr(pde);
    } else {
        if (pde != 0u) {
            (void)memory_high_page_unpin(physical_address);
            return -1;
        }
        table = (uint64_t *)page_alloc();
        if (!table) {
            (void)memory_high_page_unpin(physical_address);
            return -1;
        }
        zero_words(table, PAE_PT_ENTRIES);
        pte_store_atomic(&directory[pd_index],
            ((uint64_t)(uintptr_t)table & PTE_ADDR_MASK) |
            PTE_PRESENT | PTE_WRITABLE | PTE_USER);
    }

    if (table[pt_index] != 0u) {
        (void)memory_high_page_unpin(physical_address);
        return -1;
    }

    uint64_t value = (physical_address & PTE_ADDR_MASK) |
                     ((uint64_t)flags & PTE_FLAGS_MASK) |
                     PTE_PRESENT | PTE_USER;
    if (cpu_nx_enabled() && !(flags & PTE_EXECUTABLE))
        value |= PTE_NX;
    pte_store_atomic(&table[pt_index], value);

    if (*current_directory_slot() == pd_physical)
        __asm__ volatile ("invlpg (%0)" : : "r"(virtual_address) : "memory");
    return 0;
}

int paging_get_user_page64(uint32_t pd_physical, uint32_t virtual_address,
                           uint64_t *physical_address, uint32_t *flags)
{
    if (!pd_physical || virtual_address >= USER_LIMIT)
        return -1;

    uint32_t pdpt_index = virtual_address >> 30;
    uint32_t pd_index = (virtual_address >> 21) & 0x1FFu;
    uint32_t pt_index = (virtual_address >> 12) & 0x1FFu;
    uint64_t *directory = pd_ptr(pd_physical, pdpt_index);
    if (!directory)
        return -1;

    uint64_t pde = directory[pd_index];
    if (!(pde & PTE_PRESENT) || !(pde & PTE_USER) ||
        (pde & PDE_PAGE_SIZE))
        return -1;

    uint64_t pte = pt_ptr(pde)[pt_index];
    if (!(pte & PTE_PRESENT) || !(pte & PTE_USER))
        return -1;

    if (physical_address)
        *physical_address = pte & PTE_ADDR_MASK;
    if (flags)
        *flags = (uint32_t)(pte & PTE_FLAGS_MASK);
    return 0;
}

int paging_unmap_user_high_page_in(uint32_t pd_physical,
                                   uint32_t virtual_address,
                                   uint64_t expected_physical_address)
{
    if (!pd_physical || virtual_address >= USER_LIMIT ||
        (virtual_address & (PAGE_SIZE - 1u)) != 0u ||
        expected_physical_address < 0x10000000ULL ||
        (expected_physical_address & (PAGE_SIZE - 1u)) != 0u)
        return -1;

    uint32_t pdpt_index = virtual_address >> 30;
    uint32_t pd_index = (virtual_address >> 21) & 0x1FFu;
    uint32_t pt_index = (virtual_address >> 12) & 0x1FFu;
    uint64_t *directory = pd_ptr(pd_physical, pdpt_index);
    if (!directory)
        return -1;

    uint64_t pde = directory[pd_index];
    if (!(pde & PTE_PRESENT) || !(pde & PTE_USER) ||
        (pde & PDE_PAGE_SIZE))
        return -1;

    uint64_t *table = pt_ptr(pde);
    uint64_t pte = table[pt_index];
    if (!(pte & PTE_PRESENT) || !(pte & PTE_USER) ||
        (pte & PTE_ADDR_MASK) != expected_physical_address)
        return -1;

    pte_store_atomic(&table[pt_index], 0u);
    if (pd_physical == paging_current_address_space())
        __asm__ volatile ("invlpg (%0)" : : "r"(virtual_address) : "memory");

    return memory_high_page_unpin(expected_physical_address);
}

int paging_high_user_mapping_selftest(void)
{
    const uint32_t user_va = 0x50000000u;
    uint32_t initial_free_pages = memory_high_free_pages();
    uint32_t pd_physical = 0u;
    uint64_t physical_address = 0u;
    uint64_t observed_physical = 0u;
    uint32_t observed_flags = 0u;
    uint32_t allocated = 0u;
    uint32_t mapped = 0u;
    uint32_t release_requested = 0u;
    int result = -1;

    if (initial_free_pages == 0u)
        return 1;
    if (page_alloc_high(&physical_address) != 0)
        return -1;
    allocated = 1u;

    pd_physical = paging_create_address_space();
    if (!pd_physical) {
        /*
         * The current PAE hierarchy is intentionally backed by low,
         * identity-mapped pages. High RAM being available does not imply
         * that this low contiguous paging pool can satisfy a new address
         * space. Report that resource limitation separately from a PTE bug.
         */
        result = 2;
        goto cleanup;
    }

    if (paging_map_user_high_page_in(pd_physical, user_va, physical_address,
                                     PTE_WRITABLE) != 0)
        goto cleanup;
    mapped = 1u;

    if (paging_get_user_page64(pd_physical, user_va, &observed_physical,
                               &observed_flags) != 0 ||
        observed_physical != physical_address ||
        !(observed_flags & PTE_WRITABLE))
        goto cleanup;

    /* Legacy 32-bit lookup/unmap/flags/COW paths must not truncate this PTE. */
    uint32_t legacy_physical = 0u;
    if (paging_get_user_page(pd_physical, user_va, &legacy_physical, 0) == 0 ||
        paging_unmap_user_page_in(pd_physical, user_va,
                                 (uint32_t)physical_address) == 0 ||
        paging_set_user_page_flags(pd_physical, user_va, PTE_WRITABLE) == 0 ||
        paging_mark_cow(pd_physical, user_va) == 0)
        goto cleanup;

    /* A pending free must not reclaim a page while a user PTE owns its pin. */
    page_free_high(physical_address);
    release_requested = 1u;
    if (memory_high_page_is_allocated(physical_address) != 1)
        goto cleanup;

    if (paging_unmap_user_high_page_in(pd_physical, user_va,
                                       physical_address) != 0)
        goto cleanup;
    mapped = 0u;
    allocated = 0u;

    if (memory_high_page_is_allocated(physical_address) != 0 ||
        memory_high_free_pages() != initial_free_pages)
        goto cleanup;

    result = 0;

cleanup:
    if (mapped) {
        if (paging_unmap_user_high_page_in(pd_physical, user_va,
                                           physical_address) == 0)
            mapped = 0u;
    }
    if (pd_physical)
        paging_destroy_address_space(pd_physical);
    if (allocated && !mapped) {
        if (!release_requested)
            page_free_high(physical_address);
        allocated = 0u;
    }
    if (mapped || allocated ||
        memory_high_free_pages() != initial_free_pages)
        return -1;
    return result;
}

int paging_unmap_user_page_in(uint32_t pd_physical,uint32_t virtual_address,
                              uint32_t expected_physical_address){
    if(!pd_physical||virtual_address>=USER_LIMIT||
       (virtual_address&(PAGE_SIZE-1u))||
       (expected_physical_address&(PAGE_SIZE-1u)))return -1;
    uint32_t pdpt_index=virtual_address>>30;
    uint32_t pd_index=(virtual_address>>21)&0x1FFu;
    uint32_t pt_index=(virtual_address>>12)&0x1FFu;
    uint64_t*directory=pd_ptr(pd_physical,pdpt_index);
    if(!directory)return -1;
    uint64_t pde=directory[pd_index];
    if(!(pde&PTE_PRESENT)||!(pde&PTE_USER)||(pde&PDE_PAGE_SIZE))return -1;
    uint64_t*table=pt_ptr(pde);
    uint64_t pte=table[pt_index];
    if(!(pte&PTE_PRESENT)||!(pte&PTE_USER)||
       (pte&PTE_ADDR_MASK)>=0x10000000ULL||
       (uint32_t)(pte&PTE_ADDR_MASK)!=expected_physical_address)return -1;
    pte_store_atomic(&table[pt_index],0u);
    if(pd_physical==paging_current_address_space())
        __asm__ volatile("invlpg (%0)"::"r"(virtual_address):"memory");
    return 0;
}

int paging_set_user_page_flags(uint32_t pd_physical,uint32_t virtual_address,uint32_t flags){
    if(!pd_physical||virtual_address>=USER_LIMIT||(virtual_address&(PAGE_SIZE-1u)))return-1;
    uint32_t pdpt_index=virtual_address>>30,pd_index=(virtual_address>>21)&0x1FFu,pt_index=(virtual_address>>12)&0x1FFu;
    uint64_t*directory=pd_ptr(pd_physical,pdpt_index);if(!directory)return-1;uint64_t pde=directory[pd_index];
    if(!(pde&PTE_PRESENT)||!(pde&PTE_USER)||(pde&PDE_PAGE_SIZE))return-1;
    uint64_t*table=pt_ptr(pde);uint64_t pte=table[pt_index];
    if(!(pte&PTE_PRESENT)||!(pte&PTE_USER)||
       (pte&PTE_ADDR_MASK)>=0x10000000ULL)return-1;
    pte_store_atomic(&table[pt_index],user_pte_value((uint32_t)(pte&PTE_ADDR_MASK),flags));
    if(pd_physical==paging_current_address_space())__asm__ volatile("invlpg (%0)"::"r"(virtual_address):"memory");
    return 0;
}
int paging_mark_cow(uint32_t pd_physical,uint32_t virtual_address){
    uint32_t phys=0,flags=0;
    if(paging_get_user_page(pd_physical,virtual_address,&phys,&flags)!=0)return-1;
    if(!(flags&0x2u))return-1;
    flags=(flags&~0x2u)|PTE_COW;
    return paging_set_user_page_flags(pd_physical,virtual_address,flags);
}
int paging_resolve_cow(uint32_t pd_physical,uint32_t virtual_address){
    if(!pd_physical||virtual_address>=USER_LIMIT||(virtual_address&(PAGE_SIZE-1u)))return-1;
    uint32_t pdpt_index=virtual_address>>30,pd_index=(virtual_address>>21)&0x1FFu,pt_index=(virtual_address>>12)&0x1FFu;
    uint64_t*directory=pd_ptr(pd_physical,pdpt_index);if(!directory)return-1;
    uint64_t pde=directory[pd_index];if(!(pde&PTE_PRESENT)||!(pde&PTE_USER)||(pde&PDE_PAGE_SIZE))return-1;
    uint64_t*table=pt_ptr(pde);uint64_t pte=table[pt_index];
    if(!(pte&PTE_PRESENT)||!(pte&PTE_USER)||!(pte&PTE_COW))return-1;
    if((pte&PTE_ADDR_MASK)>=0x10000000ULL)return-1;
    uint32_t old_phys=(uint32_t)(pte&PTE_ADDR_MASK),old_flags=(uint32_t)(pte&PTE_FLAGS_MASK);
    uint32_t refs=page_refcount((void*)(uintptr_t)old_phys);if(!refs)return-1;
    if(refs==1u){
        pte_store_atomic(&table[pt_index],user_pte_value(old_phys,(old_flags|0x2u)&~(uint32_t)PTE_COW));
    }else{
        void*new_page=page_alloc();if(!new_page)return-1;
        uint8_t*dst=(uint8_t*)new_page;const uint8_t*src=(const uint8_t*)(uintptr_t)old_phys;
        for(uint32_t i=0u;i<PAGE_SIZE;++i)dst[i]=src[i];
        pte_store_atomic(&table[pt_index],user_pte_value((uint32_t)(uintptr_t)new_page,(old_flags|0x2u)&~(uint32_t)PTE_COW));
        page_free((void*)(uintptr_t)old_phys);
    }
    if(pd_physical==paging_current_address_space())__asm__ volatile("invlpg (%0)"::"r"(virtual_address):"memory");
    return 0;
}


/*
 * High-RAM COW operations are deliberately explicit. They only operate on
 * high physical leaf pages and never pass those addresses through legacy
 * uint32_t page-reference helpers.
 */
int paging_mark_user_high_cow_in(uint32_t pd_physical, uint32_t virtual_address)
{
    if (!pd_physical || pd_physical == paging_kernel_directory() ||
        cpu_current_index() != 0u ||
        (virtual_address & (PAGE_SIZE - 1u)) != 0u ||
        virtual_address >= USER_LIMIT)
        return -1;

    uint64_t *directory = pd_ptr(pd_physical, virtual_address >> 30);
    if (!directory) {
        debug_write("LIONOS:HIGH-COW-RESOLVE-DIRECTORY-FAIL\n");
        return -1;
    }
    uint64_t pde = directory[(virtual_address >> 21) & 0x1FFu];
    if (!(pde & PTE_PRESENT) || !(pde & PTE_USER) ||
        (pde & PDE_PAGE_SIZE)) {
        debug_write("LIONOS:HIGH-COW-RESOLVE-PDE-FAIL\n");
        return -1;
    }

    uint64_t *table = pt_ptr(pde);
    uint32_t index = (virtual_address >> 12) & 0x1FFu;
    uint64_t pte = table[index];
    uint64_t physical = pte & PTE_ADDR_MASK;
    if (!(pte & PTE_PRESENT) || !(pte & PTE_USER) ||
        physical < 0x10000000ULL ||
        memory_high_page_is_allocated(physical) != 1 ||
        !(pte & PTE_WRITABLE) || (pte & PTE_COW))
        return -1;

    uint64_t cow_pte = (pte & ~PTE_WRITABLE) | PTE_COW;
    /* Do not overwrite a concurrent unmap/remap or permission update. */
    if (!pte_compare_exchange(&table[index], pte, cow_pte))
        return -1;
    /* A shared address space may be active on another CPU even if it is not current here. */
    if (pd_physical == paging_current_address_space())
        __asm__ volatile ("invlpg (%0)" : : "r"(virtual_address) : "memory");
    paging_kernel_tlb_shootdown_range(virtual_address, 1u);
    return 0;
}

int paging_set_user_high_page_flags_in(uint32_t pd_physical,
                                       uint32_t virtual_address,
                                       uint64_t expected_physical_address,
                                       uint32_t flags)
{
    if (!pd_physical || cpu_current_index() != 0u ||
        virtual_address >= USER_LIMIT ||
        (virtual_address & (PAGE_SIZE - 1u)) != 0u ||
        expected_physical_address < 0x10000000ULL ||
        (expected_physical_address & (PAGE_SIZE - 1u)) != 0u)
        return -1;

    uint64_t *directory = pd_ptr(pd_physical, virtual_address >> 30);
    if (!directory)
        return -1;
    uint64_t pde = directory[(virtual_address >> 21) & 0x1FFu];
    if (!(pde & PTE_PRESENT) || !(pde & PTE_USER) ||
        (pde & PDE_PAGE_SIZE))
        return -1;

    uint64_t *table = pt_ptr(pde);
    uint32_t index = (virtual_address >> 12) & 0x1FFu;
    uint64_t old_pte = table[index];
    if (!(old_pte & PTE_PRESENT) || !(old_pte & PTE_USER) ||
        (old_pte & PTE_ADDR_MASK) != expected_physical_address)
        return -1;

    uint64_t new_pte = (old_pte & PTE_ADDR_MASK) |
                       ((uint64_t)flags & PTE_FLAGS_MASK) |
                       PTE_PRESENT | PTE_USER;
    if (cpu_nx_enabled() && !(flags & PTE_EXECUTABLE))
        new_pte |= PTE_NX;
    if (!pte_compare_exchange(&table[index], old_pte, new_pte))
        return -1;

    if (pd_physical == paging_current_address_space())
        __asm__ volatile ("invlpg (%0)" : : "r"(virtual_address) : "memory");
    paging_kernel_tlb_shootdown_range(virtual_address, 1u);
    return 0;
}

int paging_resolve_user_high_cow_in(uint32_t pd_physical,
                                    uint32_t virtual_address)
{
    if (!pd_physical || pd_physical != paging_current_address_space() ||
        cpu_current_index() != 0u ||
        (virtual_address & (PAGE_SIZE - 1u)) != 0u ||
        virtual_address >= USER_LIMIT) {
        debug_write("LIONOS:HIGH-COW-RESOLVE-GUARD-FAIL\n");
        return -1;
    }

    uint64_t *directory = pd_ptr(pd_physical, virtual_address >> 30);
    if (!directory)
        return -1;
    uint64_t pde = directory[(virtual_address >> 21) & 0x1FFu];
    if (!(pde & PTE_PRESENT) || !(pde & PTE_USER) ||
        (pde & PDE_PAGE_SIZE))
        return -1;

    uint64_t *table = pt_ptr(pde);
    uint32_t index = (virtual_address >> 12) & 0x1FFu;
    uint64_t old_pte = pte_load_atomic(&table[index]);
    uint64_t old_physical = old_pte & PTE_ADDR_MASK;
    if (!(old_pte & PTE_PRESENT) || !(old_pte & PTE_USER) ||
        !(old_pte & PTE_COW) || old_physical < 0x10000000ULL ||
        memory_high_page_is_allocated(old_physical) != 1) {
        debug_write("LIONOS:HIGH-COW-RESOLVE-OLD-PTE-FAIL\n");
        return -1;
    }

    uint64_t new_physical = 0u;
    uint32_t temporary_virtual = 0u;
    uint32_t temporary_mapped = 0u;
    uint32_t new_allocated = 0u;
    uint32_t new_pinned = 0u;

    if (page_alloc_high(&new_physical) != 0) {
        debug_write("LIONOS:HIGH-COW-RESOLVE-ALLOC-FAIL\n");
        return -1;
    }
    new_allocated = 1u;

    if (paging_map_high_page(new_physical, PTE_WRITABLE,
                             &temporary_virtual) != 0) {
        debug_write("LIONOS:HIGH-COW-RESOLVE-MAP-NEW-FAIL\n");
        goto fail;
    }
    temporary_mapped = 1u;

    const volatile uint8_t *source =
        (const volatile uint8_t *)(uintptr_t)virtual_address;
    volatile uint8_t *destination =
        (volatile uint8_t *)(uintptr_t)temporary_virtual;
    for (uint32_t i = 0u; i < PAGE_SIZE; ++i)
        destination[i] = source[i];

    if (paging_unmap_high_page(temporary_virtual) != 0) {
        debug_write("LIONOS:HIGH-COW-RESOLVE-UNMAP-NEW-FAIL\n");
        goto fail;
    }
    temporary_mapped = 0u;

    /* Transfer one persistent pin from the allocator to the new user PTE. */
    if (memory_high_page_pin(new_physical) != 0) {
        debug_write("LIONOS:HIGH-COW-RESOLVE-PIN-NEW-FAIL\n");
        goto fail;
    }
    new_pinned = 1u;

    uint64_t new_pte = (new_physical & PTE_ADDR_MASK) |
                       (old_pte & PTE_FLAGS_MASK);
    new_pte = (new_pte | PTE_PRESENT | PTE_USER | PTE_WRITABLE) & ~PTE_COW;
    if (cpu_nx_enabled() && !(old_pte & PTE_EXECUTABLE))
        new_pte |= PTE_NX;
    /*
     * The processor may set Accessed/Dirty while the source page is read.
     * Retry using the latest entry, accepting only those hardware-managed
     * bit changes and rejecting any concurrent software mapping update.
     */
    uint32_t published = 0u;
    const uint64_t hardware_bits = PTE_ACCESSED | PTE_DIRTY;
    const uint64_t stable_mask = ~hardware_bits;
    for (uint32_t attempt = 0u; attempt < 4u; ++attempt) {
        uint64_t current_pte = pte_load_atomic(&table[index]);
        if ((current_pte & stable_mask) != (old_pte & stable_mask))
            break;

        uint64_t publish_pte = new_pte | (current_pte & hardware_bits);
        if (pte_compare_exchange(&table[index], current_pte, publish_pte)) {
            published = 1u;
            break;
        }
    }
    if (!published) {
        debug_write("LIONOS:HIGH-COW-RESOLVE-PTE-CAS-FAIL\\n");
        goto fail;
    }

    /* The PTE pin now owns the page; defer physical release until it is unmapped. */
    page_free_high(new_physical);
    new_allocated = 0u;
    new_pinned = 0u;

    __asm__ volatile ("invlpg (%0)" : : "r"(virtual_address) : "memory");
    paging_kernel_tlb_shootdown_range(virtual_address, 1u);

    if (memory_high_page_unpin(old_physical) != 0) {
        debug_write("LIONOS:HIGH-COW-OLD-PAGE-UNPIN-ERROR\n");
        return -1;
    }
    return 0;

fail:
    if (temporary_mapped)
        (void)paging_unmap_high_page(temporary_virtual);
    if (new_pinned)
        (void)memory_high_page_unpin(new_physical);
    if (new_allocated)
        page_free_high(new_physical);
    return -1;
}

int paging_high_user_cow_selftest(void)
{
    enum { TEST_PAGES = 2u };
    const uint32_t user_va[TEST_PAGES] = {0x52000000u, 0x52001000u};
    const uint32_t pattern[TEST_PAGES] = {0x4C494F30u, 0x4C494F31u};
    const uint32_t child_value[TEST_PAGES] = {0x434F5730u, 0x434F5731u};
    const uint32_t parent_value[TEST_PAGES] = {0x50415230u, 0x50415231u};
    uint32_t initial_free = memory_high_free_pages();
    uint64_t shared[TEST_PAGES] = {0u, 0u};
    uint64_t child_physical[TEST_PAGES] = {0u, 0u};
    uint64_t parent_physical[TEST_PAGES] = {0u, 0u};
    uint32_t parent_pd = 0u, child_pd = 0u;
    uint32_t temporary_virtual = 0u, temporary_mapped = 0u;
    uint8_t shared_allocated[TEST_PAGES] = {0u, 0u};
    uint8_t release_requested[TEST_PAGES] = {0u, 0u};
    int result = -1;
    uint32_t failure_stage = 0u;

    /* Two shared pages, two child copies, and one in-flight parent copy. */
    if (initial_free < TEST_PAGES * 2u + 1u)
        return 1;
    if (cpu_current_index() != 0u)
        return -1;

    failure_stage = 1u;
    for (uint32_t i = 0u; i < TEST_PAGES; ++i) {
        if (page_alloc_high(&shared[i]) != 0)
            goto cleanup;
        shared_allocated[i] = 1u;
    }

    failure_stage = 2u;
    parent_pd = paging_create_address_space();
    if (!parent_pd) {
        result = 2;
        goto cleanup;
    }
    failure_stage = 3u;
    child_pd = paging_create_address_space();
    if (!child_pd) {
        /* Keep the partially created parent in the normal cleanup path. */
        result = 2;
        goto cleanup;
    }

    failure_stage = 4u;
    for (uint32_t i = 0u; i < TEST_PAGES; ++i) {
        if (paging_map_high_page(shared[i], PTE_WRITABLE,
                                 &temporary_virtual) != 0)
            goto cleanup;
        temporary_mapped = 1u;
        volatile uint32_t *words =
            (volatile uint32_t *)(uintptr_t)temporary_virtual;
        words[0] = pattern[i];
        words[1] = ~pattern[i];
        if (words[0] != pattern[i] || words[1] != ~pattern[i])
            goto cleanup;
        if (paging_unmap_high_page(temporary_virtual) != 0)
            goto cleanup;
        temporary_mapped = 0u;

        if (paging_map_user_high_page_in(parent_pd, user_va[i], shared[i],
                                         PTE_WRITABLE) != 0 ||
            paging_map_user_high_page_in(child_pd, user_va[i], shared[i],
                                         PTE_WRITABLE) != 0)
            goto cleanup;
    }

    failure_stage = 5u;
    /* The two address spaces now own all persistent pins. */
    for (uint32_t i = 0u; i < TEST_PAGES; ++i) {
        page_free_high(shared[i]);
        release_requested[i] = 1u;
        shared_allocated[i] = 0u;
    }

    failure_stage = 6u;
    for (uint32_t i = 0u; i < TEST_PAGES; ++i) {
        if (paging_mark_user_high_cow_in(parent_pd, user_va[i]) != 0 ||
            paging_mark_user_high_cow_in(child_pd, user_va[i]) != 0)
            goto cleanup;
        uint32_t parent_flags = 0u, child_flags = 0u;
        uint64_t parent_mapping = 0u, child_mapping = 0u;
        if (paging_get_user_page64(parent_pd, user_va[i], &parent_mapping,
                                   &parent_flags) != 0 ||
            paging_get_user_page64(child_pd, user_va[i], &child_mapping,
                                   &child_flags) != 0 ||
            parent_mapping != shared[i] || child_mapping != shared[i] ||
            !(parent_flags & PTE_COW) || (parent_flags & PTE_WRITABLE) ||
            !(child_flags & PTE_COW) || (child_flags & PTE_WRITABLE))
            goto cleanup;
    }

    /* Resolve both child pages and verify each receives independent backing. */
    failure_stage = 7u;
    paging_switch_address_space(child_pd);
    failure_stage = 8u;
    for (uint32_t i = 0u; i < TEST_PAGES; ++i) {
        if (paging_resolve_user_high_cow_in(child_pd, user_va[i]) != 0) {
            debug_write(i == 0u
                ? "LIONOS:HIGH-COW-CHILD-API-FAIL-0\n"
                : "LIONOS:HIGH-COW-CHILD-API-FAIL-1\n");
            goto cleanup;
        }
        uint32_t flags = 0u;
        if (paging_get_user_page64(child_pd, user_va[i], &child_physical[i],
                                   &flags) != 0 ||
            child_physical[i] == shared[i] ||
            !(flags & PTE_WRITABLE) || (flags & PTE_COW) ||
            memory_high_page_is_allocated(shared[i]) != 1 ||
            memory_high_page_is_allocated(child_physical[i]) != 1) {
            debug_write(i == 0u
                ? "LIONOS:HIGH-COW-CHILD-VERIFY-FAIL-0\n"
                : "LIONOS:HIGH-COW-CHILD-VERIFY-FAIL-1\n");
            goto cleanup;
        }
        volatile uint32_t *words =
            (volatile uint32_t *)(uintptr_t)user_va[i];
        if (words[0] != pattern[i] || words[1] != ~pattern[i]) {
            debug_write(i == 0u
                ? "LIONOS:HIGH-COW-CHILD-DATA-FAIL-0\n"
                : "LIONOS:HIGH-COW-CHILD-DATA-FAIL-1\n");
            goto cleanup;
        }
        words[0] = child_value[i];
        if (words[0] != child_value[i]) {
            debug_write(i == 0u
                ? "LIONOS:HIGH-COW-CHILD-WRITE-FAIL-0\n"
                : "LIONOS:HIGH-COW-CHILD-WRITE-FAIL-1\n");
            goto cleanup;
        }
        if (paging_resolve_user_high_cow_in(child_pd, user_va[i]) == 0) {
            debug_write(i == 0u
                ? "LIONOS:HIGH-COW-CHILD-REPEAT-RESOLVE-FAIL-0\n"
                : "LIONOS:HIGH-COW-CHILD-REPEAT-RESOLVE-FAIL-1\n");
            goto cleanup;
        }
    }

    /* The parent remains COW until it independently resolves each page. */
    failure_stage = 9u;
    paging_switch_address_space(parent_pd);
    failure_stage = 10u;
    for (uint32_t i = 0u; i < TEST_PAGES; ++i) {
        uint32_t flags = 0u;
        if (paging_get_user_page64(parent_pd, user_va[i], 0, &flags) != 0 ||
            !(flags & PTE_COW) || (flags & PTE_WRITABLE) ||
            paging_resolve_user_high_cow_in(parent_pd, user_va[i]) != 0 ||
            paging_get_user_page64(parent_pd, user_va[i], &parent_physical[i],
                                   &flags) != 0 ||
            parent_physical[i] == shared[i] ||
            parent_physical[i] == child_physical[i] ||
            !(flags & PTE_WRITABLE) || (flags & PTE_COW) ||
            memory_high_page_is_allocated(shared[i]) != 0 ||
            memory_high_page_is_allocated(parent_physical[i]) != 1)
            goto cleanup;
        volatile uint32_t *words =
            (volatile uint32_t *)(uintptr_t)user_va[i];
        if (words[0] != pattern[i] || words[1] != ~pattern[i])
            goto cleanup;
        words[0] = parent_value[i];
        if (words[0] != parent_value[i])
            goto cleanup;
    }

    /* Switching back must preserve both child pages and their independent data. */
    failure_stage = 11u;
    paging_switch_address_space(child_pd);
    failure_stage = 12u;
    for (uint32_t i = 0u; i < TEST_PAGES; ++i) {
        volatile uint32_t *words =
            (volatile uint32_t *)(uintptr_t)user_va[i];
        if (words[0] != child_value[i] || words[1] != ~pattern[i] ||
            memory_high_page_is_allocated(child_physical[i]) != 1)
            goto cleanup;
    }

    result = 0;

cleanup:
    if (result != 0) {
        switch (failure_stage) {
        case 1u: debug_write("LIONOS:HIGH-COW-STAGE-01-ALLOC-SHARED-FAIL\n"); break;
        case 2u: debug_write("LIONOS:HIGH-COW-STAGE-02-CREATE-PARENT-FAIL\n"); break;
        case 3u: debug_write("LIONOS:HIGH-COW-STAGE-03-CREATE-CHILD-FAIL\n"); break;
        case 4u: debug_write("LIONOS:HIGH-COW-STAGE-04-MAP-OR-SEED-FAIL\n"); break;
        case 5u: debug_write("LIONOS:HIGH-COW-STAGE-05-RELEASE-SHARED-FAIL\n"); break;
        case 6u: debug_write("LIONOS:HIGH-COW-STAGE-06-MARK-COW-FAIL\n"); break;
        case 7u: debug_write("LIONOS:HIGH-COW-STAGE-07-SWITCH-CHILD-FAIL\n"); break;
        case 8u: debug_write("LIONOS:HIGH-COW-STAGE-08-RESOLVE-CHILD-FAIL\n"); break;
        case 9u: debug_write("LIONOS:HIGH-COW-STAGE-09-SWITCH-PARENT-FAIL\n"); break;
        case 10u: debug_write("LIONOS:HIGH-COW-STAGE-10-RESOLVE-PARENT-FAIL\n"); break;
        case 11u: debug_write("LIONOS:HIGH-COW-STAGE-11-RESTORE-CHILD-FAIL\n"); break;
        case 12u: debug_write("LIONOS:HIGH-COW-STAGE-12-CHILD-ISOLATION-FAIL\n"); break;
        default: debug_write("LIONOS:HIGH-COW-STAGE-UNKNOWN-FAIL\n"); break;
        }
    }
    paging_switch_address_space(paging_kernel_directory());
    if (temporary_mapped)
        (void)paging_unmap_high_page(temporary_virtual);
    if (child_pd)
        paging_destroy_address_space(child_pd);
    if (parent_pd)
        paging_destroy_address_space(parent_pd);
    for (uint32_t i = 0u; i < TEST_PAGES; ++i)
        if (shared_allocated[i] && !release_requested[i])
            page_free_high(shared[i]);
    if (memory_high_free_pages() != initial_free) {
        debug_write("LIONOS:HIGH-COW-CLEANUP-ACCOUNTING-FAIL\n");
        return -1;
    }
    return result;
}

int paging_get_user_page(uint32_t pd_physical, uint32_t virtual_address,
                         uint32_t *physical_address, uint32_t *flags) {
    if (!pd_physical || virtual_address >= USER_LIMIT) return -1;

    uint32_t pdpt_index = virtual_address >> 30;
    uint32_t pd_index = (virtual_address >> 21) & 0x1FFu;
    uint32_t pt_index = (virtual_address >> 12) & 0x1FFu;

    uint64_t *directory = pd_ptr(pd_physical, pdpt_index);
    if (!directory) return -1;
    uint64_t pde = directory[pd_index];
    if (!(pde & PTE_PRESENT) || !(pde & PTE_USER) ||
        (pde & PDE_PAGE_SIZE)) return -1;

    uint64_t *table = pt_ptr(pde);
    uint64_t pte = table[pt_index];
    if (!(pte & PTE_PRESENT) || !(pte & PTE_USER) ||
        (pte & PTE_ADDR_MASK) >= 0x10000000ULL) return -1;

    if (physical_address) *physical_address = (uint32_t)(pte & PTE_ADDR_MASK);
    if (flags) *flags = (uint32_t)(pte & PTE_FLAGS_MASK);
    return 0;
}

int paging_user_page_executable(uint32_t pd_physical,uint32_t virtual_address){
    uint32_t flags=0u;
    if(paging_get_user_page(pd_physical,virtual_address&~(PAGE_SIZE-1u),0,&flags)!=0)
        return 0;
    return (flags&PTE_EXECUTABLE)!=0u;
}

void paging_destroy_address_space(uint32_t pd_physical) {
    if (!pd_physical || pd_physical == paging_kernel_directory()) return;

    uint32_t base = pd_physical;
    uint64_t *root = (uint64_t *)(uintptr_t)base;
    for (uint32_t i = 0; i < PAE_ROOT_ENTRIES; ++i) {
        uint64_t *directory = (uint64_t *)(uintptr_t)(base + (i + 1u) * PAGE_SIZE);
        for (uint32_t j = 0; j < PAE_PD_ENTRIES; ++j) {
            uint64_t pde = directory[j];
            /*
             * Kernel-shared mappings are supervisor-only and therefore have
             * PTE_USER clear. Only private userspace page tables are freed.
             */
            if ((pde & (PTE_PRESENT | PTE_USER)) == (PTE_PRESENT | PTE_USER) &&
                !(pde & PDE_PAGE_SIZE)) {
                uint64_t *table = pt_ptr(pde);
                for (uint32_t k = 0u; k < PAE_PT_ENTRIES; ++k) {
                    uint64_t pte = table[k];
                    uint64_t mapped_physical = pte & PTE_ADDR_MASK;
                    if ((pte & (PTE_PRESENT | PTE_USER)) ==
                            (PTE_PRESENT | PTE_USER) &&
                        mapped_physical >= 0x10000000ULL)
                        (void)memory_high_page_unpin(mapped_physical);
                }
                page_free((void *)(uintptr_t)(pde & PTE_ADDR_MASK));
            }
        }
        root[i] = 0;
    }

    for (uint32_t i = 0; i < PROCESS_PAGING_PAGES; ++i)
        page_free((void *)(uintptr_t)(base + i * PAGE_SIZE));
}

void paging_switch_address_space(uint32_t pd_physical) {
    if (!pd_physical || pd_physical == *current_directory_slot()) return;
    *current_directory_slot() = pd_physical;
    __asm__ volatile ("mov %0, %%cr3" : : "r"(pd_physical) : "memory");
}

uint32_t paging_current_address_space(void) {
    return *current_directory_slot();
}
