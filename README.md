# facilis

ОС на Rust для x86_64, BIOS. Ядро simplex - framekernel по мотивам [Asterinas](https://asterinas.github.io/book/kernel/the-framekernel-architecture.html): весь код в одном адресном пространстве, unsafe собран в компактном слое `frame`, драйверы `dev` и сервисы `fs`, `proc`, `elf`, `syscall` написаны на safe Rust под `#[forbid(unsafe_code)]`. Два CPU: BSP и один AP, тики от LAPIC-таймеров, ядра находятся через ACPI MADT. Версия 0.33.14, 74 syscall: 33 с Linux-номерами и 41 своим с базой 4096 (последний - msync).

## Слои

```
ring 3   ~50 программ на Rust и C поверх библиотеки vulgaris
         int 0x80: номер в rax, аргументы в rdi, rsi, rdx, r10, r8, r9
kernel   safe-сервисы: syscall, proc (планировщик, fork CoW), fs (FCFSv3), elf
dev      safe-драйверы: serial, keyboard, rtc, ata, fbcon, fbfont,
         legacy (PIC/PIT) - все под forbid(unsafe_code)
frame    unsafe TCB: mem, tables, task, stubs, smp, io (порты, uart), lk
```

## Что умеет

| блок | детали |
| --- | --- |
| планировщик | вытесняющий, тик 10 мс, 64 слота задач с переиспользованием, локальные очереди на каждый CPU, idle через hlt |
| процессы | fork с copy-on-write (PTE bit 9, refcount на кадрах), spawn-семейство с argv/envp и перенаправлением концов пайпа, зомби до wait, монотонные pid |
| память | bitmap-аллокатор кадров с refcount, адресное пространство на задачу, brk, mmap с VMA-трекером, ленивое выделение anon-страниц по фолту, MAP_SHARED file mmap с записью обратно при munmap и msync, ELF-сегменты по требованию, авто-рост стека до 2 МиБ по fault, mprotect со сплитом регионов, munmap частями, MAP_SHARED и MAP_PRIVATE, mmap файлов с чтением постранично |
| файлы | FCFSv3: суперблок, FAT-цепочки, каталоги по 17 записей, hard links, rename, rmtree, unlink tombstone с мягким удалением при открытых fd |
| монтирование | до трёх устройств, mount поверх непустого каталога с тенью и возвратом при umount, EBUSY на открытых fd |
| кэш | write-back, 128 секторов, LRU, сброс по возрасту из idle, fsync, одношаговый журнал сектора с реплеем при монтировании, статистика через cachestat |
| пайпы | буфер 4096 байт, FIFO-очереди ждущих, счётчик писателей с eof, named FIFO через mknod S_IFIFO |
| сигналы | sigaction, kill, sigreturn, SA_RESTART с отмоткой RIP на int 0x80, rt-сигналы 32-63 со значением, sigprocmask с маской на время хендлера, sigaltstack, kill группы через отрицательный pid, SIGCHLD при выходе ребёнка, poll для пайпов и клавиатуры, wait с WNOHANG, SIGSTOP и SIGCONT, ^C как SIGINT, фолты ring 3 как SIGSEGV и SIGILL |
| tty | группы процессов и сессии, setpgid, getpgid, setsid, tcsetpgrp, tcgetpgrp, SIGTTIN на чтение из фоновой группы |
| псевдо-ФС | /proc: uptime, meminfo, version, tasks, /proc/<pid> с живым статусом; /dev: null, zero |
| синхронизация | семафоры, рекурсивные мьютексы с владением по pid, condition variables |
| загрузка образа | ELF64 в ring 3, guard-страница стека, #PF, #GP и #UD убивают задачу кодами 139, 135, 132 |
| консоль | framebuffer с шрифтом 8x16, серийный COM1 через 16550 для логов |
| SMP | trampoline в реальном режиме на 0x8000, INIT-SIPI, per-CPU идентификация через TR, AP-тик от LAPIC |

## ABI

`int 0x80`, номер в `rax`, до шести аргументов в регистрах, стек не используется. Простые операции - Linux-номера, вызовы с нашими структурами (spawn-семейство, семафоры, мьютексы, статистика) - блок с базой 4096, где аргументы упакованы сдвигами. Ошибки - отрицательные posix-коды, старые вызовы отдают `u64::MAX`. Пути в Linux-блоке - NUL-строки до 64 байт, в блоке facilis - пара указатель и длина.

## Системные вызовы

Linux-блок, номера совпадают с x86_64 Linux:

| № | вызов | аргументы |
| --- | --- | --- |
| 0 | read | fd, buf, count |
| 1 | write | fd, buf, count |
| 2 | open | path, flags |
| 3 | close | fd |
| 8 | lseek | fd, offset, whence |
| 9 | mmap | addr, len, prot, flags, fd, off |
| 10 | mprotect | addr, len, prot |
| 11 | munmap | addr, len |
| 12 | brk | new break |
| 14 | rt_sigprocmask | how, newset, oldset, sigsetsize |
| 17 | pread64 | fd, buf, count, offset |
| 18 | pwrite64 | fd, buf, count, offset |
| 19 | readv | fd, iovec, count |
| 20 | writev | fd, iovec, count |
| 22 | pipe | buf на 16 байт |
| 24 | sched_yield | - |
| 32 | dup | fd |
| 35 | nanosleep | timespec |
| 39 | getpid | - |
| 60 | exit | code |
| 74 | fsync | fd |
| 82 | rename | old, new |
| 83 | mkdir | path |
| 84 | rmdir | path |
| 86 | link | old, new |
| 87 | unlink | path |
| 110 | getppid | - |
| 131 | sigaltstack | ss, old ss |
| 133 | mknod | path, mode |
| 186 | gettid | - |
| 228 | clock_gettime | clk, timespec |
| 231 | exit_group | code |
| 257 | openat | dirfd, path, flags |

Блок facilis (база 4096):

| № | вызов | аргументы |
| --- | --- | --- |
| 4096 | spawn | name ptr, name len |
| 4097 | spawnex | name, len, blob&#124;len<<48 |
| 4098 | spawn_in | name, len, handle&#124;mode<<32 |
| 4099 | wait | pid |
| 4100 | info | buf ptr, cap |
| 4101 | clock | buf ptr, cap |
| 4102 | sleep | ms |
| 4103 | yield | - |
| 4104 | fdinfo | fd |
| 4105 | list | path, len, buf&#124;cap<<48 |
| 4106 | readfile | path, len, buf&#124;cap<<48 |
| 4107 | cachestat | buf ptr |
| 4108 | sem_create | init |
| 4109 | sem_wait | handle |
| 4110 | sem_post | handle |
| 4111 | cv_create | - |
| 4112 | cv_wait | cv, sem |
| 4113 | cv_signal | cv |
| 4114 | cv_broadcast | cv |
| 4115 | rmtree | path, len |
| 4116 | mutex_create | - |
| 4117 | mutex_lock | handle |
| 4118 | mutex_unlock | handle |
| 4119 | mutex_trylock | handle |
| 4120 | taskstat | - |
| 4121 | spawn_adv | name, len, blob, handle&#124;mode<<32 |
| 4122 | framestat | - |
| 4123 | sigaction | sig, handler, trampoline, flags |
| 4124 | kill | pid, sig |
| 4125 | sigreturn | uctx ptr |
| 4126 | fork | - |
| 4127 | mount | dev, path, len |
| 4128 | setpgid | pid, pgid |
| 4129 | getpgid | pid |
| 4130 | setsid | - |
| 4131 | tcsetpgrp | pgid |
| 4132 | tcgetpgrp | - |
| 4133 | sigqueue | pid, sig, value |
| 4134 | umount | path, len |

## vulgaris

Единая библиотека userland: `sys` (обвязка syscall, errno, аллокатор, print!/println!, сигтрамплин), `cabi` (C-ABI staticlib `libvulgaris.a`) и `io` (core::fmt для Rust-программ). malloc, calloc и realloc - first-fit над brk-кучей. stdio на чистом C (`stdio.c`) поверх write и read: printf с флагами, шириной и точностью, line-buffered stdout, fgets со stdin. C-программы собираются gcc freestanding `-mgeneral-regs-only` против `libvulgaris.a`, линковка общим `link.ld`.

## Запуск

```sh
./build.sh
qemu-system-x86_64 -drive format=raw,file=build/facilis.img -display none -serial stdio -m 256 -smp 2
```

Нужен nightly Rust с `rust-src` и `llvm-tools-preview` (`rust-toolchain.toml`) и gcc для C-программ. `build.sh` собирает юзерленд, вшивает `init` в ядро, остальные ELF раскладывает в FAT (`bin/`, `etc/motd`), создаёт `data.img` и `extra.img`. Ввод клавиш в QEMU идёт через монитор и `sendkey`, так же работает CI: он грузит образ с `-smp 2`, вбивает команды через `tools/keys.py` и сверяет serial-вывод со 172 паттернами, по одному на каждый тест.

## Структура

```
simplex/        ядро (crate simplex, target x86_64-simplex)
  src/frame/    unsafe TCB: mem (кадры, CoW), tables, task, stubs, smp,
                io (порты, uart), lk
  src/dev/      safe-драйверы под forbid(unsafe_code): serial, keyboard,
                rtc, ata, fbcon, fbfont, legacy
  src/          safe-сервисы под forbid(unsafe_code): fs, proc, elf, syscall
user/           юзерленд (target x86_64-facilis)
  vulgaris/     библиотека: sys, cabi, io, stdio.c
  init/         первый процесс, вшит в ядро
  shell/        команды, пайпы, права, переживает ^C
  fetch/        псевдо-neofetch с маскотом
  прочее/       утилиты ФС (ls, cat, mkfile, lnk, pw, zap), синхронизация
                (race, cv, mux), fork-тесты (forktest, wpfork, shm),
                сигналы (rt, stp, sigrestart, sigmask, ttin, pgrp), mmap (memmap, mmapf),
                C-тесты (cworld, cstdio, csig, csgv, cill), краши (crash, crashgp)
tools/          img (сборщик образа), mkdata (генератор дисков), keys.py (ввод для CI)
build.sh        сборка всего и образа
```

## Роадмап

Ближайшее:

- `syscall`/`sysret` вместо `int 0x80`. Сейчас все системные вызовы идут через программное прерывание: одинаковый путь сохранения регистров, проверка кольца и vDSO-подобная обёртка для каждого вызова. Пара `syscall`/`sysret` (star MSR, LSTAR/STAR/SFMASK) убирает приказной переход и даёт быстрый путь для горячих вызовов (`read`/`write`/`clock`), а `int 0x80` остаётся совместимым входом.
- UEFI вместо BIOS. Сейчас образ собирается DiskImageBuilder'ом с BIOS-стадиями; переход на UEFI-загрузку (gop вместо vbe, таблицы EFI вместо memory-map из прерываний) снимает ограничение 16-битной стадии.

Дальше:

- Расширение VFS: смонтированные деревья уже есть (`umnt`, `mount`), следующий шаг - слой суперблоков/узлов с общим кешем, чтобы fs-драйверы (FAT в md, pseudo, будущие) жили за одним интерфейсом.
- Сетевой стек: драйвер NIC (virtio-net/e1000), ARP/IP/UDP снизу вверх, сокеты как ещё один тип файловых дескрипторов поверх существующих прав.
