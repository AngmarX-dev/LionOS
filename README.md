# LionOS — Rust Native Kernel

<p align="center">
  <strong>مهاجرت کرنل LionOS از C به Rust</strong>
</p>

<p align="center">
  <img src="assets/kernel-progress-clean.svg?v=374" alt="LionOS kernel capability progress" width="600" height="38">
</p>
<p align="center"><strong>LionOS progress — 18%</strong></p>

<p align="center">
  <a href="https://github.com/AngmarX-dev/LionOS/actions/workflows/rust-kernel-ci.yml?query=branch%3Amigration%2Frust-native-kernel">
    <img src="https://github.com/AngmarX-dev/LionOS/actions/workflows/rust-kernel-ci.yml/badge.svg?branch=migration/rust-native-kernel" alt="Rust Kernel CI status">
  </a>
  <img src="https://img.shields.io/badge/target-i686--unknown--none-blue" alt="i686 freestanding target">
  <img src="https://img.shields.io/badge/environment-no__std-orange" alt="no_std">
</p>

## وضعیت پیشرفت

**برآورد فعلی قابلیت‌های کرنل: ۱۸٪**

این درصد، برآوردی تقریبی از میزان قابلیت‌های پیاده‌سازی‌شده برای رسیدن به یک کرنل عمومی و مستقل است؛ نه درصد تبدیل کد C به Rust و نه نسبت تعداد خطوط کد. مبنا، قابلیت‌های واقعی موجود، یکپارچگی آن‌ها و زیرسامانه‌های مهمی است که هنوز پیاده‌سازی نشده‌اند.

نوار بالا و این عدد یک معیار واحد را نشان می‌دهند. رابط گرافیکی خارج از محدودهٔ این مهاجرت است.

## محدودهٔ پروژه

- انتقال و توسعهٔ **کرنل** به Rust.
- حفظ هدف freestanding و محیط `no_std` برای هدف `i686-unknown-none`.
- انجام تمام تغییرات این مسیر روی شاخهٔ `migration/rust-native-kernel`.
- عدم انجام کار روی رابط گرافیکی در این مرحله.

## قابلیت‌های پیاده‌سازی‌شده

- زیرساخت بوت و اعتبارسنجی اطلاعات Multiboot2.
- راه‌اندازی معماری x86، شناسایی قابلیت‌های CPU، GDT، TSS و IDT.
- مدیریت فریم‌های حافظهٔ فیزیکی و زیرساخت صفحه‌بندی PAE.
- مدیریت وقفه‌های استثنا و کنترل‌کنندهٔ وقفهٔ legacy 8259 PIC.
- پایه‌های درایورهای PIT، RTC، صفحه‌کلید PS/2 و خروجی سریال.
- زمان‌بندی تعاونی وظایف، مدیریت زمینه و مسیرهای sleep مبتنی بر tick.
- آزمون‌های زمان بوت و اعتبارسنجی QEMU برای قراردادهای مهم کرنل.

این موارد به معنی تکمیل زیرسامانه‌های متناظر در سطح یک سیستم‌عامل عمومی نیستند؛ هر قابلیت فقط در محدوده‌ای که واقعاً پیاده‌سازی و اعتبارسنجی شده است محسوب می‌شود.

## شکاف‌های اصلی تا یک کرنل عمومی

- اجرای user mode و رابط system call.
- فرایندها، فضای آدرس مستقل و جداسازی کامل حافظه.
- زمان‌بندی preemptive و handoff امن از مسیر وقفه به scheduler.
- مدیریت حافظهٔ مجازی کامل و TLB shootdown بین پردازنده‌ها.
- VFS و فایل‌سیستم‌ها، ذخیره‌سازی بلوکی و درایورهای گسترده.
- پشتهٔ شبکه، سوکت‌ها و پروتکل‌های اصلی.
- پشتیبانی کامل SMP، APIC/x2APIC و مدیریت چندپردازنده‌ای.
- مدل درایور توسعه‌پذیر، ماژول‌های کرنل و قابلیت‌های امنیتی پیشرفته.

## نقشهٔ راه

نقشهٔ راه اجرایی و جزئیات milestoneها در تاریخچهٔ مهندسی نگهداری می‌شود. گزارش تغییرات، اصلاحات CI، آزمون‌های رگرسیون و تصمیم‌های فنی از README جدا شده‌اند تا صفحهٔ اصلی کوتاه و قابل‌مرور بماند.

**[مشاهدهٔ گزارش‌ها و تاریخچهٔ مهندسی کرنل](report/report.md)**

## ساخت و اعتبارسنجی

گردش‌کار [Rust Kernel CI](https://github.com/AngmarX-dev/LionOS/actions/workflows/rust-kernel-ci.yml?query=branch%3Amigration%2Frust-native-kernel) کرنل را می‌سازد، ELF مربوط به Multiboot2 را بررسی می‌کند، ISO مبتنی بر GRUB تولید می‌کند، QEMU را اجرا می‌کند و نشانگرهای آزمون سریال را بررسی می‌کند.

موفقیت QEMU جایگزین آزمون روی سخت‌افزار واقعی نیست.
