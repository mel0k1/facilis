# facilis

ОС на Rust, x86_64, BIOS. Ядро simplex - framekernel: unsafe-код собран в модуле `frame` (TCB: lk, mem, task, stubs, tables, ata, fbcon, keyboard, serial, rtc, legacy), сервисы (fs, proc, elf, syscall) собраны с `#[forbid(unsafe_code)]`. По мотивам [Asterinas](https://asterinas.github.io/book/).

48 syscall: 26 Linux-номеров и 22 своих с базой 4096. Образ 8 МБ, FAT на 8192 кластерах, write-back кэш, вытесняющий планировщик с тиком 10 мс.

```
┌──────────────────────────────────────────────┐
│  facilis userland (ring 3)                   │
│  init · fetch · hello · clock · shell ·      │
│  gen · sum · fdump · probe · ls · cat ·      │
│  mkfile · counter · race · zap · cv ·        │
│  pw · lnk · mux · slots · noop · iov · fuzz  │
│  crash · crashgp · adv · heap · smash · err  │
│  C-программы на vulgaris: cworld · cstdio ·  │
├──────────────────────────────────────────────┤
│  syscall ABI: int 0x80, 6 аргументов         │
│  Linux-номера: read · write · open/openat ·  │
│  close · lseek · brk · pread64/pwrite64 ·    │
│  pipe · dup · nanosleep · getpid · exit ·    │
│  exit_group · rename · mkdir · rmdir ·       │
│  link · unlink · writev/readv · gettid ·     │
│  sched_yield · clock_gettime                 │
│  свой блок 4096+: spawn · spawnex ·          │
│  spawn_in · spawn_adv · wait · info ·        │
│  clock · sleep · yield · fdinfo · list ·     │
│  readfile · cachestat · sem_* · cv_* ·       │
│  rmtree · mutex_* · taskstat · framestat ·   │
│  sigaction · kill · sigreturn                │
├──────────────────────────────────────────────┤
│  safe kernel services (simplex)              │
│  планировщик · процессы со слотами и         │
│  teardown'ом · ELF-загрузчик · ФС с кэшем ·  │
│  пайпы с правами · семафоры · мьютексы ·     │
│  fd-таблицы · куча · bitmap-аллокатор        │
│  кадров · сигналы с доставкой на выходе из   │
│  syscall · консоль на framebuffer (шрифт     │
│  8x16, вывод ядра и shell) · syscall'ы       │
├──────────────────────────────────────────────┤
│  frame - минимальный unsafe TCB              │
│  stab-функции · физическая память через      │
│  offset-map · правка таблиц страниц ·        │
│  GDT/IDT · TSS · PIC/PIT · serial ·          │
│  PS/2 клавиатура · RTC (CMOS) · ATA PIO+IRQ  │
└──────────────────────────────────────────────┘
```

## Модули ядра

| модуль | задача |
| --- | --- |
| frame/serial | COM1, лог и консоль |
| frame/keyboard | PS/2, порт 0x60, scancode set 1 в ASCII, shift/ctrl, ^C дает SIGINT, буфер 256 |
| frame/rtc | CMOS 0x70/0x71, ожидание флага обновления, BCD, 12/24 ч |
| frame/ata | PIO, identify primary master, LBA28 через 0x1F0-0x1F7, DRQ через IRQ14 с фолбэком на опрос |
| frame/tables | offset-map физической памяти от загрузчика, правка таблиц страниц |
| frame/stubs | входы прерываний и syscall, сохранение контекста, FXSAVE, кадр idle |
| frame/legacy | PIC (IRQ14 размаскирован), PIT, EOI, тики |
| frame/lk | TAS-локи для всего, что берут и IRQ: cli на удержании, восстановление IF на выходе; per-lock tracking, дамп слотов в serial при stuck |
| frame/mem | кадры (bump + bitmap), куча, адресные пространства, user_read/user_write, switch_cr3, zero_frame/write_frame |
| frame/task | кадры задач (read/write/snapshot), activate, idle, fpu-снимки, aligned_box |
| fs, proc, elf, syscall | safe-слой с forbid(unsafe_code): планировщик, ELF64, FAT, пайпы, fd, syscall |

## ABI

`int 0x80`, номер в `rax`, до шести аргументов в `rdi`, `rsi`, `rdx`, `r10`, `r8`, `r9` (куча не используется). Простые операции - Linux-номера, поверх них в userland собирается библиотека `vulgaris` (обвязка syscall + libc для C по мотивам [c-ward](https://github.com/sunfishcode/c-ward)). Вызовы, которые тянут наши структуры (spawn-семейство, семафоры, мьютексы, cv, статистика), - блок с базой 4096, там упаковка аргументов битовыми сдвигами и свобода эволюции.

Ошибки: отрицательный posix-код (errno-конвенция), старые вызовы отдают `u64::MAX`. Пути в Linux-блоке - NUL-строки до 64 байт, флаги Linux (`O_CREAT=0x40`, `AT_FDCWD=-100` в openat без per-dirfd); в блоке facilis - пара «указатель, длина». Всё 64-битное, `sys_info` печатает `arch x86_64`.

## Системные вызовы

Linux-блок (номера совпадают с x86_64 Linux):

| № | вызов | аргументы | результат |
| --- | --- | --- | --- |
| 0 | read | fd, buf, count | прочитано байт, блокируется |
| 1 | write | fd, buf, count | записано байт |
| 2 | open | path, flags, mode (игнорируется) | fd или u64::MAX |
| 3 | close | fd | 0 или u64::MAX |
| 8 | lseek | fd, offset, whence (0/1/2) | новая позиция |
| 12 | brk | новый break | break, 0 - запрос текущего |
| 17 | pread64 | fd, buf, count, offset | прочитано байт, позиция fd не трогается |
| 18 | pwrite64 | fd, buf, count, offset | записано байт, позиция fd не трогается |
| 19 | readv | fd, iovec, count | прочитано байт, iovec по 16 байт |
| 20 | writev | fd, iovec, count | записано байт |
| 22 | pipe | buf (16 байт) | 0, buf получает fd чтения и записи |
| 24 | sched_yield | - | 0 |
| 32 | dup | fd | новый fd или u64::MAX |
| 35 | nanosleep | timespec (sec, nsec) | не возвращает до срока |
| 39 | getpid | - | pid |
| 60 | exit | code | не возвращает |
| 82 | rename | old, new | 0 или u64::MAX |
| 83 | mkdir | path, mode (игнорируется) | 0 или u64::MAX |
| 84 | rmdir | path | 0 или u64::MAX |
| 86 | link | old, new | 0 или u64::MAX |
| 87 | unlink | path | 0 или u64::MAX |
| 186 | gettid | - | tid |
| 228 | clock_gettime | clk (0/1), timespec | 0, timespec получает sec/nsec |
| 231 | exit_group | code | не возвращает |
| 257 | openat | dirfd (пока только AT_FDCWD=-100), path, flags | fd или ошибка errno |

Блок facilis (база 4096):

| № | вызов | аргументы | результат |
| --- | --- | --- | --- |
| 4096 | spawn | name ptr, name len | pid или 0 |
| 4097 | spawnex | name ptr, name len, blob&#124;len<<48 | pid или 0 |
| 4098 | spawn_in | name ptr, name len, handle&#124;mode<<32 | pid или 0 |
| 4099 | wait | pid | код выхода или u64::MAX |
| 4100 | info | buf ptr, buf len | записано байт |
| 4101 | clock | buf ptr, buf len | записано «YYYY-MM-DD HH:MM:SS» |
| 4102 | sleep | ms | не возвращает до срока |
| 4103 | yield | - | 0 |
| 4104 | fdinfo | fd | тип&#124;права<<8&#124;handle<<16 |
| 4105 | list | path ptr, path len, buf&#124;cap<<48 | число записей |
| 4106 | readfile | path ptr, path len, buf&#124;cap<<48 | прочитано байт |
| 4107 | cachestat | buf ptr | 0, buf получает hits/misses/flushes |
| 4108 | sem_create | init | дескриптор семафора |
| 4109 | sem_wait | handle | 0 или блокируется |
| 4110 | sem_post | handle | 0 |
| 4111 | cv_create | - | дескриптор condition variable |
| 4112 | cv_wait | cv handle, sem handle | 0 или блокируется |
| 4113 | cv_signal | cv handle | 0 |
| 4114 | cv_broadcast | cv handle | число разбуженных |
| 4115 | rmtree | path ptr, path len | 0 или u64::MAX |
| 4116 | mutex_create | - | дескриптор мьютекса |
| 4117 | mutex_lock | handle | 0 или блокируется |
| 4118 | mutex_unlock | handle | 0 или u64::MAX |
| 4119 | mutex_trylock | handle | 0 или u64::MAX |
| 4120 | taskstat | - | живые<<32&#124;всего рождений |
| 4121 | spawn_adv | name ptr, name len, blob&#124;len<<48, handle&#124;mode<<32 | pid или 0 |
| 4122 | framestat | - | всего кадров<<32&#124;свободно |
| 4123 | sigaction | sig, handler, trampoline | старый handler или ошибка errno |
| 4124 | kill | pid, sig | 0 или ошибка errno |
| 4125 | sigreturn | uctx ptr | восстанавливает контекст |

## vulgaris: библиотека userland

Крейт `vulgaris` - единая библиотека userland: модуль `sys` (обвязка syscall, errno, аллокатор, сигтрамп), модуль `cabi` (C-ABI слой: read/write/openat/malloc/strerror/signal, staticlib `libvulgaris.a`) и модуль `io` (print!/println! через core::fmt для Rust-программ). Ядро отдаёт отрицательные posix-коды, C видит `-1` и `errno` через `__errno_location`.

| слой | что внутри |
| --- | --- |
| прямые Linux-номера | write, read, openat, close, lseek, pread64, pwrite64, dup, pipe, mkdir, rmdir, unlink, clock_gettime, getpid, gettid, sched_yield |
| перевод на блок 4096 | sbrk, sleep, usleep, strerror, сигналы |
| malloc, calloc, realloc | first-fit над brk-кучей |
| stdio | printf, fprintf, vprintf, vfprintf, sprintf, snprintf, puts, putchar, fputs, fwrite, fgets, getchar, fread, fflush |

stdio - обычный C (`user/vulgaris/src/stdio.c`) поверх write/read, ядро о буферах не знает. stdout line-buffered: сброс на `\n`, на переполнении и перед чтением stdin; stderr сразу; stdin с буфером 256. Форматтер: флаги `-` и `0`, ширина, точность, длины `l`, `ll`, `h`, `hh`, `z`.

Сигналы: `sigaction` (4123) регистрирует обработчик и тримплин, `kill` (4124) ставит pending-бит, `sigreturn` (4125) возвращает контекст. Доставка на выходе из syscall: на user-стек кладётся 160-байтовый слепок контекста с тримплином, `iretq` переписывается в обработчик с номером сигнала в `rdi`. Без обработчика - exit с кодом 128 плюс номер сигнала. Фолты ring 3 доставляются хендлеру так же, как обычные сигналы: #PF - SIGSEGV, #GP и #UD - SIGILL; без хендлера - kill. ^C в консоли - SIGINT всем задачам, кроме init: спящие и ждущие клавиатуру просыпаются с EINTR, shell держит пустой обработчик и переживает.

Сборка C-программ: gcc freestanding `-nostdlib -ffreestanding -mgeneral-regs-only -fcf-protection=none` (SSE в ring 3 не включён), против `libvulgaris.a`, линковка общим `link.ld`.

## Процессы

| свойство | механика |
| --- | --- |
| планировщик | вытесняющий, тик PIT 10 мс, idle - hlt с прерываниями |
| адресное пространство | свои таблицы страниц, стек ring 3, стек ядра, fd-таблица |
| слоты | 64, переиспользуются; `Done(code)` - зомби до `wait`, при переполнении освобождается старейший зомби |
| pid | монотонный счётчик, не используется второй раз, повторный `wait` - как `ECHILD` |
| образ | только `init` вшит в ядро, остальные ELF читаются с диска по FAT-цепочке |
| spawn-семейство | spawn (4096), spawnex (4097, argv/envp), spawn_in (4098, пайп-конец), spawn_adv (4121, всё сразу: режим 1 - read-конец в fd 0, режим 2 - write-конец в fd 1) |
| fork | fork (4126): копия адресного пространства с copy-on-write, родителю - pid ребёнка, ребёнку 0, кадры с refcount, таблицы страниц копируются по уровням |

fork клонирует текущую задачу: пользовательские кадры получают refcount, страницы помечаются read-only с софт-битом CoW (PTE bit 9), таблицы страниц копируются по уровням, ядро и разделяемые ветки p4 - общие. Запись в такую страницу ловит #PF: при refcount больше единицы кадр копируется, каждый получает свой, при единственном владельце страница возвращает себе writable; родительский TLB сбрасывается перезагрузкой cr3. На выходе `destroy_space` снимает refcount и возвращает кадр только последнему владельцу. Ядро трогает пользовательскую память через ручной обход таблиц и физические маппинги, поэтому CR0.WP для CoW ничего не даёт; вместо него `user_write_in` видит CoW-бит в листе и вызывает `cow_resolve_at` для целевого адресного пространства (TLB сбрасывается только если оно текущее), так что запись из другого процесса не портит разделяемый кадр. Тест `wpfork`: ребёнок висит на пустом пайпе с буфером и канарейкой в одной странице .bss, отец пишет в пайп из своего контекста - ребёнок получает данные в приватную копию, канарейка отца чиста: `wpfork: child got [wp ok]`, `wpfork: parent clean`. Тест `forktest`: ребёнок меняет своё слово, родитель видит старое значение - `forktest: child sees 42`, `forktest: parent code 7 secret 41`.

Коды выхода задач:

| код | причина |
| --- | --- |
| 139 | page fault из ring 3 |
| 135 | general protection fault из ring 3 |
| 132 | undefined instruction (#UD) из ring 3 |
| 128 плюс номер сигнала | сигнал без обработчика |

Тест `slots`: сто `noop`-процессов, `taskstat` (4120) и `framestat` (4122) до и после. Паттерн `slots: ok live=3 spawned=100`, кадры возвращаются (`frames: ok free=N of M`).

Блокировки, общие с прерываниями, - через `lk` (см. таблицу модулей): SCHED и клавиатурный буфер держатся с cli, тик не может влететь в критическую секцию планировщика. Спин свыше порога печатает в serial дамп: держатель, полный список слотов с состояниями и сохранёнными контекстами, длина ready-очереди.

## Кадры

| свойство | механика |
| --- | --- |
| аллокатор | bitmap, 1 бит на кадр 4 КиБ; 256 МБ RAM - 8 КиБ bitmap; в heap-памяти |
| bootstrap | bump до инициализации кучи, разданные адреса в журнале в .bss |
| alloc_frame | первый свободный бит со стартовой подсказкой |
| free_frame | возврат в пул, паника на двойном освобождении |
| destroy_space | cr3 переключается на корневой p4 загрузчика, обход приватных p4: кадры данных свободны, затем p1, p2, p3, p4; общие записи (offset-map, boot info, старшая половина, слот образа) не трогаются |
| teardown | в exit_current под cli, прерывания включаются перед уходом в планировщик |

## Файловая система (FCFSv3)

Дерево узлов с одним корнем; FCFSv3-суперблок, FAT-цепочки, каталоги по 17 записей в кластере. Устройства: primary master - загрузочный диск, primary slave и secondary master - дополнительные, у каждого свои FAT, fat_lba и data_start, кэш ключуется парой (устройство, lba), dirty-сброс уходит на свой диск. `mount` (4127) вешает корень устройства на существующий пустой каталог: поддерево читается с диска и встраивается в общее дерево, все узлы помечают номер устройства, пути дальше работают прозрачно. При загрузке ядро монтирует dev1 в `/data` и dev2 в `/extra`; тест `mounttest` читает посаженные на образы файлы с разным содержимым, пишет на оба устройства и повторно монтирует dev2 в `/mnt` из userland: `mount: seed data ok`, `mount: seed extra ok`, `mount: rw data ok`, `mount: rw extra ok`, `mount: user mount ok`.

| параметр | значение |
| --- | --- |
| суперблок | LBA 8192, магия `FCFSv3`, LBA корня, положение FAT и данных |
| FAT | 32 сектора, u32 на кластер: 0 свободен, `0xFFFFFFFF` конец цепочки |
| кластер | 512 байт |
| запись каталога | 28 байт: имя, тип, стартовый кластер, размер; до 17 на кластер, заголовок `FCFSDIR` |
| кэш | write-back, 128 секторов, LRU; грязные старше 2 с сбрасываются из idle-ветки планировщика; статистика `cachestat` (4107) |

Операции:

| операция | механика |
| --- | --- |
| чтение/запись | позиционные через fd, `lseek` (SEEK_SET/SEEK_CUR/SEEK_END); `pread64`/`pwrite64` позицию не трогают; запись расширяет FAT-цепочку |
| link (86) | второе имя с тем же стартовым кластером; данные живы до последнего имени и последнего fd; запись через одно имя обновляет размер во всех; каталоги не линкуются |
| unlink (87), rmdir (84) | tombstone (тип `0xFF`, слот переиспользуется); файл открыт - мягкое удаление: имя исчезает, цепочка освобождается при закрытии последнего fd (`on_last_close`); зомби-узел читается и пишется через живые fd |
| rename (82) | запись переносится, кластеры не трогаются, fd остаются валидными; каталоги перелинковываются на нового родителя, цикл запрещён проверкой предков |
| rmtree (4115) | рекурсивно, дети первыми |

Тесты:

| программа | serial-паттерн |
| --- | --- |
| pw | `pw: pwrite/pread/lseek ok` |
| mkfile, cat, ls | `mkfile: wrote 600 read 600 match ok`, `FATCHAIN`, `WRITEOK` |
| lnk | `lnk: hard links ok` |
| zap, zapkill | `zapkill: unlinked`, `zap: path gone ok`, `zap: fd read ok`, `zap: closed, freed` |
| mv, rm -r | `mv: ok`, `DEEPXVAL` |

## Синхронизация

| объект | syscalls | блокировка | тест |
| --- | --- | --- | --- |
| семафор | sem_create 4108, sem_wait 4109, sem_post 4110 | `BlockedSem(h)`, post будит первого ждущего прямо в syscall-стаб с готовым результатом | race: `race: unsync=1` без семафора, `race: locked=2` с ним |
| мьютекс | mutex_create 4116, mutex_lock 4117, mutex_unlock 4118, mutex_trylock 4119 | владелец по pid, счётчик рекурсии, на нуле владение уходит первому ждущему; разблокировка чужого - ошибка | mux: `mux: recursion ok`, `mux: owner ok`, `mux: locked=2` |
| condvar | cv_create 4111, cv_wait 4112, cv_signal 4113, cv_broadcast 4114 | атомарное отпускание мьютекса, очереди sem и cv разделены состояниями, Mesa-перепроверка | cv: `cv: woken=2` |

## Дескрипторы и пайпы

Таблица fd: 0 - клавиатура, 1 - консоль, 2 - stderr, дальше свободные. Запись: тип (закрыт, клавиатура, консоль, пайп, файл), права (чтение, запись), у файла своя позиция. `read`/`write` проверяют права до буфера, `fdinfo` (4104) отдаёт тип и права, `dup` (32) копирует в первый свободный слот. Тест `fdump`: `fd0 keyboard`, `dup: fd3 console`, `fd3 closed`; `probe` на write-конце - `fd1 read denied`, на read-конце - `fd0 write denied`.

`pipe` (22): буфер 4096 байт, пара дескрипторов в 16-байтовый буфер пользователя. Запись в полный блокирует писателя, чтение из пустого - читателя, байты доставляются через таблицы страниц читателя. Счётчик писателей: dup увеличивает, close и выход уменьшают, на нуле пайп помечается eof - читатель допивает остаток и получает 0. Родитель закрывает оба конца после спавна, иначе eof не наступит. Перенаправление - `spawn_in`/`spawn_adv`. Тест `pipe`: `gen` в `sum`, `sum: 15`.

Ожидание стоит на await-очередях: у каждого пайпа свои FIFO-списки читателей и писателей (task id), у клавиатуры своя очередь; сканирования всей таблицы задач на пробуждении больше нет. Очередь валидирует запись перед отдачей: задача должна всё ещё ждать этот же объект, просроченные выбрасываются. Писатель тащит читателей из очереди, пока в буфере остаются данные, EOF будит всех разом. Тест `pipeq`: fork порождает двух читателей, оба висят на пустом пайпе, записи alpha и beta достаются строго по очереди - `pipeq: first got [alpha]`, `pipeq: second got [beta]`.

## MAP_SHARED и MAP_PRIVATE

mmap принимает флаги через a4: MAP_SHARED (1) записывает диапазон в task.shared, fork_space для таких страниц делает refcount++ без снятия WRITABLE - оба процесса пишут в один кадр и видят записи друг друга; MAP_PRIVATE (2) и умолчание - прежний CoW через BIT_9. munmap и destroy_space работают через refcount без изменений. Тест `shm`: ребёнок видит запись отца в shared-область и его ответная запись читается отцом (`shm: child read ok`, `shm: shared ok`), в private-области запись ребёнка не попадает к отцу (`shm: private ok`).

## umount и монтирование поверх непустого

mount_dev больше не требует пустой каталог: прежние дети узла уходят в SHADOW-список и возвращаются при umount (4134). umount проверяет EBUSY - открытые fd внутри поддерева монтирования запрещают снятие, поддерево определяется проходом по parent-цепочке. Данные устройства при umount не освобождаются - перемонтирование возвращает содержимое. Тест `umnt`: файл на корневой ФС под точкой монтирования, mount dev1 поверх, файл на dev1, подложка невидима, umount с открытым fd даёт EBUSY, после закрытия снимается и подложка читается: `umnt: mounted`, `umnt: over ok`, `umnt: shadowed ok`, `umnt: busy ok`, `umnt: under ok`.

## mmap файлов

mmap (линуксовый 9) принимает fd в a5 и off в a6: fd != 0 - файловое отображение. Кадры выделяются и нулятся как раньше, содержимое файла копируется постранично через fs::read_at с офсетом; за концом файла - нули. Отображение приватное: CoW при fork, запись в память файл не меняет. mmap_file в vulgaris - обёртка (addr, len, prot, fd, off), анонимные вызовы (a5=0) не изменились. Тест `mmapf`: 8 КиБ файла с паттерном читаются из памяти, запись в память не попадает в файл, второе отображение с off=4096 видит вторую половину.

## Named pipes: mknod и FIFO

mknod - линуксовый номер 133 - с mode S_IFIFO (0x1000) создаёт FIFO-узел KIND_FIFO с живым пайпом (handle в node.start); другие типы узлов и повторное имя отклоняются. fd_open на FIFO отдаёт FdKind::Pipe с правами R|W; открытие на запись сбрасывает eof-флаг пайпа (новый цикл читатель-писатель). unlink снимает FIFO через unlink_soft без дисковых операций. Тест `fifo`: дубликат mknod даёт ошибку, ребёнок-читатель блокируется на пустом FIFO, отец пишет `fifo msg`, ребёнок получает ровно 8 байт, unlink и повторный open дают ENOENT.

## /proc/<pid>, ppid и getppid

open("/proc/<pid>") отдаёт живой статус: pid, ppid, pgid, sid, state (ready/blocked-*/sleeping/stopped/done), fds. Узел создаётся лениво в дереве как KIND_PSEUDO с особым индексом, pid лежит в node.size, содержимое генерируется при каждом чтении. Задачи получили ppid (init - 0, fork и spawn наследуют от отца); getppid - линуксовый номер 110. Тест `proc`: свой статус содержит pid, ребёнок сверяет getppid с отцовским статусом, спящий ребёнок виден как state sleeping, SIGSTOP переключает его в state stopped, SIGCONT+SIGTERM дают exit 143.

## SIGSTOP и SIGCONT

kill с 19 (SIGSTOP) и 20 (SIGTSTP) переводит задачу в State::Stopped: она снимается с планировщика, контекст и fd сохраняются, wait не сообщает об остановке. 18 (SIGCONT) или любой другой сигнал продолжают остановленную задачу; SIGSTOP нельзя перехватить (sigaction даёт EINVAL, как и на SIGKILL). Умолчательное действие SIGCONT - продолжение, не смерть. Тест `stp`: ребёнок тикает раз в 200 мс, отец останавливает его на 300 мс и продолжает: `stp: stopped`, `stp: resumed`, ребёнок добивает тики и выходит с 0.

## rt-сигналы и sigqueue

NSIG поднят до 64; сигналы 32-63 хранятся в rtq как пары (номер, значение) без дедупликации, sigqueue (4133) кладёт значение, kill шлёт rt с нулевым. Хэндлер получает значение во втором аргументе (RSI) - старые хэндлеры fn(sig) продолжают работать. Поставка FIFO через signal_tail. Тест `rt`: два sigqueue(34) себе с 111 и 222, оба хэндлера отработали: `rt: sig 34 val 111`, `rt: sig 34 val 222`, `rt: count 2`.

## SIGTTIN

Активная группа терминала при загрузке равна группе init (pid 0 - следующее id начинается с нуля, TERM ставится динамически в boot). Чтение клавиатуры из группы, не совпадающей с активной, возвращает EIO и ставит SIGTTIN (21) в pending: с хэндлером задача продолжает после сигнала, без - умирает 149. Пишущие группы не ограничиваются (TOSTOP/SIGTTOU не реализованы). Тест `ttin`: ребёнок в новой группе с хэндлером на 21 читает fd 0, получает EIO, ловит сигнал: `ttin: sig 21 caught`, `ttin: read eio`.

## Группы процессов и терминал

Каждая задача несёт pgid и sid; spawn наследует их от породителя (fork+exec семантика), boot-задача - группа и сессия номер 1, fork наследует напрямую. setpgid (4128) переводит задачу в свою новую группу (pid==0/себя) или в существующую группу той же сессии, getpgid (4129), setsid (4130) запрещён лидеру группы, tcsetpgrp (4131) ставит активную группу терминала (с проверкой существования), tcgetpgrp (4132) читает её; чтения с клавиатуры пока не ограничиваются активной группой - SIGTTIN оставлен на потом. Тест `pgrp`: ребёнок делает setpgid(0, 0) - новая группа в той же сессии, отец переводит терминал на группу ребёнка (валидация по сессии, зомби тоже считаются) и возвращает назад: `pgrp: child pg N`, `pgrp: child grp ok`, `pgrp: tc ok`, `pgrp: child code 0`.

## Виртуальная память

Анонимный mmap (9), mprotect (10), munmap (11) над областью 0x6000_0000..+8 МБ с bump-аллокатором слотов в задаче (fork наследует). prot собирает флаги PTE напрямую: PRESENT+USER+NX, WRITABLE по PROT_WRITE, NX снимается по PROT_EXEC; munmap снимает лист и возвращает кадр в refcount-учёт, mprotect переписывает флаги листа с invlpg. Тест `memmap`: пишет и читает новую область, child после fork пытается писать в PROT_READ-страницу и умирает 139, munmap возвращает кадры: `memmap: base ok`, `memmap: rw ok`, `memmap: child ro code 139`, `memmap: munmap ok`.

## VFS и псевдо-ФС

Дерево узлов обслуживает три бэкенда: FCFS-устройства (dev в узле, свой FAT и data_start у каждого), псевдо-файлы и загрузочный образ. Псевдо-бэкенд - трейт `PseudoFile` (generate/writable/accept) за трейт-объектом: содержимое рождается при чтении, записи уходят в accept. При загрузке ядро монтирует `/proc` (uptime, meminfo, version, tasks) и `/dev` (null, zero) в пустые каталоги: `fs: pseudo /proc (4 files)`, `fs: pseudo /dev (2 files)`. Тест `proctest` читает все четыре файла /proc, пишет в null и читает нули из zero: `proctest: uptime ok`, `proctest: meminfo ok`, `proctest: version ok`, `proctest: tasks ok`, `proctest: null ok`, `proctest: zero ok`.

## Сигналы

Доставка - на хвосте syscall-возврата, по одному сигналу за раз; `pendingq` - FIFO-очередь с повторами, битовая маска поверх неё осталась для быстрой проверки на пустоту. `sigaction` (4123) принимает флаги: SA_RESTART перезапускает прерванную блокировку - планировщик отматывает RIP на два байта назад к `int 0x80`, регистры аргументов в сохранённом контексте не тронуты, и системный вызов выполняется заново; без флага возвращается EINTR. Частично выполненный write в полный пайп не рестартует - только EINTR. `kill` будит заблокированные задачи: клавиатура, сон, пайпы, семафоры, мьютексы, cv, wait. Обработчик SIGINT у shell без SA_RESTART, поэтому wait в шелле крутит цикл по EINTR. Тест `sigrestart`: ребёнок висит на пустом пайпе с SA_RESTART-обработчиком SIGUSR1, `kill` его будит и перезапускает read, данные от отца приходят после - `sigrestart: handler ran`, `sigrestart: read restarted`, `sigrestart: ok`.

## Исключения ring 3

Обработчики #PF и #GP смотрят `code_segment` прерванного контекста: пользовательский селектор - задача убивается той же механикой, что и штатный выход (fds закрываются, писатели пайпа уходят, `destroy_space` возвращает кадры, ждущие `wait` получают код). Фолт в ядре - диагностика и halt. Тесты: `crash` читает по дикому адресу (`[shell] exit 139`), `crashgp` дёргает `int 0x21` из ring 3 (`[shell] exit 135`), система продолжает работать.

## SMP и APIC: набросок дизайна

Сейчас ядро однопроцессорное: один BSP, PIT на 10 мс, прерывания гасятся cli-критсекциями, всё глобальное состояние (SCHED, PIPES, TREE, PSEUDO, KBQ, TERM) обслуживается одним ядром. Путь к SMP разбивается на пять слоёв.

1. Обнаружение: парсинг ACPI RSDP и RSDT, MADT даёт список LAPIC-идентификаторов и флаг BSP/AP; QEMU с `-smp 4` отдаёт четыре записи. Контроль - `CPUID.01H:EBX[23:16]` (число логических ядер).
2. Запуск AP: trampoline на фиксированной низкой странице (например 0x8000, real-mode вход): SIPI с вектором страницы дважды после INIT-IRR; AP исполняет пролог, строит свои GDT/TSS/IDT и встаёт на `hlt` до сигнала. Стек для AP выделяется в старшей памяти, адрес кладётся в ячейку trampoline перед SIPI.
3. Per-CPU: через `wrmsr` KernelGSBase держится указатель на per-cpu блок: текущий слот задачи, стек ядра, счётчик тиков, локальная статистика. Мутабельные глобалы (CURRENT_ID, копии состояния планировщика) переносятся в блок; lk уже годится для SMP (AtomicBool с Acquire/Release корректен между ядрами), так что SCHED может остаться общим на первое время, а ready-очередь делится позже.
4. Таймер и прерывания: PIT остаётся на BSP, LAPIC-таймер в TSC-deadline режиме раздаёт тики локально каждому ядру; IPI через ICR. Legacy PIC уходит, все обработчики подтверждают EOI в LAPIC; клавиатура и ATA маршрутизируются через I/O APIC RTE на выбранное ядро.
5. Синхронизация и TLB: CoW и munmap получают TLB-shootdown: инициатор шлёт IPI (вектор 0xF0) со списком страниц, ядра инвалидируют и подтверждают; до этого флаши корректны, пока страницы не шарятся между ядрами.

Порядок внедрения: trampoline и MADT, per-cpu GS-блок, LAPIC-таймер вместо PIT, IPI-shootdown, и только потом разбиение ready-очереди на per-core очереди с work-stealing.

## Запуск

```sh
./build.sh
qemu-system-x86_64 -drive format=raw,file=build/facilis.img -display none -serial stdio -m 256
```

`build.sh`: юзерленд собирается cargo, C-программы - gcc против `libvulgaris.a`; в образ вшивается только `init`, остальные ELF раскладываются в FAT (`bin/`, `etc/motd`). Нужен nightly с `rust-src` и `llvm-tools-preview` (`rust-toolchain.toml`).

Ядро грузится через BIOS-загрузчик `bootloader 0.11`: paging, GDT/IDT/TSS, таймер, клавиатура, ATA, дерево ФС, передача управления `init` в ring 3. `init` запускает `fetch`, `hello`, `clock` и поднимает `shell`. Ввод клавиш в QEMU - через монитор (`-monitor unix:/tmp/qemu-mon.sock,server,nowait`, `sendkey`), так делает CI (`tools/keys.py`).

## Структура репозитория

```
simplex/        ядро (crate simplex, target x86_64-simplex)
  src/frame/    unsafe TCB: lk, mem, task, serial, keyboard, rtc, ata,
                tables, stubs, legacy, fbcon; экспортируемые символы
                syscall_dispatch/timer_dispatch/keyboard_dispatch - шимы
  src/          safe-слой ядра (fs, proc, elf, syscall) под forbid(unsafe_code)
user/           юзерленд (target x86_64-facilis)
  vulgaris/     библиотека userland: sys (syscall, errno, аллокатор, print!/println!),
                cabi (C-ABI staticlib) + stdio.c (printf/fgets с буферизацией)
  cworld/       C: malloc, openat, errno, clock_gettime
  cstdio/       тест stdio: форматтер, snprintf, fgets со stdin
  csig/         тест сигналов: обработчик SIGUSR1 и дефолтный SIGUSR2
  csgv/         C: обработчик SIGSEGV ловит null-deref
  cill/         C: обработчик SIGILL ловит ud2
  spin/         бесконечный цикл с sleep, жертва ^C
  sigok/        доказательство живости shell после ^C
  init/         первый процесс, вшит в ядро
  fetch/        псевдо-neofetch с маскотом
  hello/        проверка getpid
  clock/        время RTC и sleep
  shell/        разбор строк на слова, пайпы, права, ls, cat с аргументами
  gen/          генератор чисел для пайпа
  sum/          сумматор со stdin
  fdump/        дамп fd-таблицы с dup/close
  probe/        проверка прав на концы пайпа
  ls/           каталоги через list (с аргументом-путём)
  cat/          файл по argv или etc/motd
  mkfile/       mkdir + дерево каталогов + запись + чтение назад из FAT
  counter/      воркер race: wait/read/sleep/write/post
  race/         два воркера на семафоре и без него
  zap/          unlink при открытых fd, чтение через зомби-дескриптор
  zapkill/      дочерний unlink для zap
  cv/           condition variable: два воркера, broadcast, счётчик
  cvwaiter/     воркер cv: mutex/read-flag/cv_wait/пере-захват
  pw/           pwrite/pread по смещению 100 и lseek
  lnk/          жёсткая ссылка: общие данные, unlink имён, освобождение
  mux/          мьютекс: рекурсия, владелец, два воркера на захвате
  muxchild/     воркер мьютекса: trylock/unlock-чужой и фаза захвата
  slots/        сто noop-процессов подряд, taskstat и framestat
  noop/         мгновенный exit(0) для переиспользования слотов
  crash/        чтение по дикому адресу: #PF, задачу убивает ядро
  crashgp/      int 0x21 из ring 3: #GP, задачу убивает ядро
  adv/          spawn_adv одним вызовом: argv и write-конец пайпа
  advchild/     ребёнок adv: печатает числа 1..N в перенаправленный fd 1
  heap/         malloc/calloc/realloc поверх brk-кучи
  smash/        переполнение стека: срабатывание guard-страницы
  err/          errno-конвенция: EBADF/EACCES через отрицательные коды
tools/img/      сборщик образа: bootloader + суперблок, FAT, каталоги и файлы
tools/keys.py   ввод клавиш через QEMU-монитор для CI
build.sh        сборка всего и образа
```
