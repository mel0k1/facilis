# facilis

Простая операционная система на Rust. Ядро - simplex, архитектура - framekernel по мотивам [Asterinas](https://asterinas.github.io/book/). Unsafe-код собран в маленьком «frame», это база доверия системы (TCB). Всё остальное - safe Rust, который компилятор проверяет целиком.

```
┌──────────────────────────────────────────────┐
│  facilis userland (ring 3)                   │
│  init · fetch                                │
├──────────────────────────────────────────────┤
│  syscall ABI: int 0x80                       │
│  write · exit · spawn · wait · info          │
├──────────────────────────────────────────────┤
│  safe kernel services (simplex)              │
│  планировщик · процессы · ELF-загрузчик      │
│  куча · аллокатор кадров · обработчики       │
├──────────────────────────────────────────────┤
│  frame - минимальный unsafe TCB              │
│  stab-функции · физическая память через      │
│  offset-map · правка таблиц страниц ·        │
│  GDT/IDT · TSS · PIC/PIT · serial            │
└──────────────────────────────────────────────┘
```

## Framekernel

В monolithic-ядре доверять приходится всему коду ядра. В microkernel та же история с межпроцессным взаимодействием и кучей пользовательских сервисов. Framekernel берёт середину: unsafe Rust сосредоточен в маленьком «frame» (у нас это модуль `frame`), а поверх него всё написано в safe-подмножестве. Корректность frame гарантирует память всей системы. Код выше frame не может сломать память, не написав unsafe явно, и компилятор такое видит.

В simplex это выражается так:

- `frame/serial` - вывод в COM1, единственный канал логирования и консоли.
- `frame/tables` - доступ к физической памяти через offset-map, который делает загрузчик, и примитивы редактирования таблиц страниц.
- `frame/stubs` - ассемблерные входы прерываний и syscall (сохранение/восстановление контекста, FXSAVE), плюс обработка memcpy/memset для no_std.
- `frame/legacy` - PIC, PIT, EOI, тики времени.
- `mem`, `proc`, `elf`, `syscall` - safe-слой: bump-аллокатор кадров, куча, адресные пространства, задачи с вытесняющим планировщиком, парсер ELF64, системные вызовы.

## Запуск

```sh
./build.sh
qemu-system-x86_64 -drive format=raw,file=build/facilis.img -display none -serial stdio -m 256
```

`build.sh` собирает юзерленд (`init`, `fetch`), вшивает их ELF в ядро и создаёт загрузочный образ `build/facilis.img`. Параметры `IMG_KERNEL`, `IMG_OUT` передаются сборщику образа. Для работы нужен nightly с `rust-src` и `llvm-tools-preview` (см. `rust-toolchain.toml`).

Ядро грузится через BIOS-загрузчик из состава `bootloader 0.11`, настраивает paging, GDT/IDT/TSS, включает таймер и передаёт управление `init` в ring 3. `init` спавнит `fetch`, тот печатает маскота и информацию о системе, оба завершаются, ядро останавливается.

## Системные вызовы

| № | вызов | аргументы (rax, rdi, rsi, rdx) | результат |
| --- | --- | --- | --- |
| 0 | write | fd, ptr, len | записано байт |
| 1 | exit | code | не возвращает |
| 2 | spawn | name ptr, name len | pid или 0 |
| 3 | wait | pid | код выхода или u64::MAX |
| 4 | info | buf ptr, buf len | записано байт |

## Структура репозитория

```
simplex/        ядро (crate simplex, target x86_64-simplex)
  src/frame/    unsafe TCB
  src/          safe-слой ядра
user/           юзерленд (target x86_64-facilis)
  api/          simplex-api: обвязка syscall
  init/         первый процесс
  fetch/        псевдо-neofetch с маскотом
tools/img/      сборщик загрузочного образа (DiskImageBuilder)
build.sh        сборка всего и образа
```
