# facilis

Простая операционная система на Rust. Ядро - simplex, архитектура - framekernel по мотивам [Asterinas](https://asterinas.github.io/book/). Unsafe-код собран в маленьком «frame», это база доверия системы (TCB). Всё остальное - safe Rust, который компилятор проверяет целиком.

```
┌──────────────────────────────────────────────┐
│  facilis userland (ring 3)                   │
│  init · fetch · hello · clock · shell        │
├──────────────────────────────────────────────┤
│  syscall ABI: int 0x80                       │
│  write · exit · spawn · wait · info · read   │
│  clock · sleep · getpid · yield              │
├──────────────────────────────────────────────┤
│  safe kernel services (simplex)              │
│  планировщик · процессы · ELF-загрузчик      │
│  куча · аллокатор кадров · системные вызовы  │
├──────────────────────────────────────────────┤
│  frame - минимальный unsafe TCB              │
│  stab-функции · физическая память через      │
│  offset-map · правка таблиц страниц ·        │
│  GDT/IDT · TSS · PIC/PIT · serial ·          │
│  PS/2 клавиатура · RTC (CMOS)                │
└──────────────────────────────────────────────┘
```

## Framekernel

В monolithic-ядре доверять приходится всему коду ядра. В microkernel та же история с межпроцессным взаимодействием и кучей пользовательских сервисов. Framekernel берёт середину: unsafe Rust сосредоточен в маленьком «frame» (у нас это модуль `frame`), а поверх него всё написано в safe-подмножестве. Корректность frame гарантирует память всей системы. Код выше frame не может сломать память, не написав unsafe явно, и компилятор такое видит.

В simplex это выражается так:

- `frame/serial` - вывод в COM1, единственный канал логирования и консоли.
- `frame/keyboard` - драйвер PS/2 клавиатуры: чтение порта 0x60, перевод scancode set 1 в ASCII, учёт shift, кольцевой буфер на 256 байт.
- `frame/rtc` - драйвер часов реального времени: CMOS-порты 0x70/0x71, ожидание флага обновления, разбор BCD и 12/24-часового формата.
- `frame/tables` - доступ к физической памяти через offset-map, который делает загрузчик, и примитивы редактирования таблиц страниц.
- `frame/stubs` - ассемблерные входы прерываний и syscall (сохранение/восстановление контекста, FXSAVE), кадр idle-задачи, memcpy/memset для no_std.
- `frame/legacy` - PIC, PIT, EOI, тики времени.
- `mem`, `proc`, `elf`, `syscall` - safe-слой: bump-аллокатор кадров, куча, адресные пространства, задачи с вытесняющим планировщиком, парсер ELF64, системные вызовы.

## Процессы

Каждая задача живёт в своём адресном пространстве: свои таблицы страниц, свои стеки в ring 3. Планировщик вытесняющий, таймер PIT дёргает контекст каждые 10 мс. Задачи блокируются по-настоящему: `wait` ждёт завершения потомка, `sleep` спит до тика, `read` ждёт клавишу. Пока все спят, ядро входит в idle-контекст (hlt с включёнными прерываниями), а не крутится впустую. Прерывание клавиатуры или таймера будит нужную задачу и кладёт результат прямо в её стек.

## Запуск

```sh
./build.sh
qemu-system-x86_64 -drive format=raw,file=build/facilis.img -display none -serial stdio -m 256
```

`build.sh` собирает юзерленд (`init`, `fetch`, `hello`, `clock`, `shell`), вшивает их ELF в ядро и создаёт загрузочный образ `build/facilis.img`. Для работы нужен nightly с `rust-src` и `llvm-tools-preview` (см. `rust-toolchain.toml`).

Ядро грузится через BIOS-загрузчик из состава `bootloader 0.11`, настраивает paging, GDT/IDT/TSS, включает таймер и клавиатуру и передаёт управление `init` в ring 3. `init` запускает `fetch`, `hello` и `clock`, затем поднимает `shell`. Shell читает строку с клавиатуры, спавнит программу по имени и ждёт её. В QEMU клавиши можно вводить через монитор: `-monitor unix:/tmp/qemu-mon.sock,server,nowait` и `sendkey`, так делает CI (скрипт `tools/keys.py`).

## Системные вызовы

| № | вызов | аргументы (rax, rdi, rsi, rdx) | результат |
| --- | --- | --- | --- |
| 0 | write | fd, ptr, len | записано байт |
| 1 | exit | code | не возвращает |
| 2 | spawn | name ptr, name len | pid или 0 |
| 3 | wait | pid | код выхода или u64::MAX |
| 4 | info | buf ptr, buf len | записано байт |
| 5 | read | fd=0, buf ptr, cap | прочитано байт, блокируется до клавиши |
| 6 | clock | buf ptr, buf len | записано «YYYY-MM-DD HH:MM:SS» |
| 7 | sleep | ms | не возвращает до срока |
| 8 | getpid | - | pid |
| 9 | yield | - | 0 |

## Структура репозитория

```
simplex/        ядро (crate simplex, target x86_64-simplex)
  src/frame/    unsafe TCB: serial, keyboard, rtc, tables, stubs, legacy
  src/          safe-слой ядра
user/           юзерленд (target x86_64-facilis)
  api/          simplex-api: обвязка syscall
  init/         первый процесс
  fetch/        псевдо-neofetch с маскотом
  hello/        проверка getpid
  clock/        время RTC и sleep
  shell/        интерактивный спавн программ
tools/img/      сборщик загрузочного образа (DiskImageBuilder)
tools/keys.py   ввод клавиш через QEMU-монитор для CI
build.sh        сборка всего и образа
```
