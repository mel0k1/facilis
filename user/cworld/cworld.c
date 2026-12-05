/* cworld: first C program on facilis.
 *
 * Built freestanding (-nostdlib -ffreestanding) against libcward.a, the
 * c-ward ABI layer over the kernel's syscall surface. Everything below is
 * plain C: write/malloc/openat/read/close/getpid/clock_gettime/errno all
 * resolve to cward's extern "C" symbols, which translate to either
 * linux-number syscalls or the 4096+ block.
 */

typedef unsigned long u64;
typedef long i64;
typedef unsigned int u32;
typedef long i64_len;

/* libcward.a prototypes */
int write(int fd, const void *buf, u64 len);
int read(int fd, void *buf, u64 len);
int openat(int dirfd, const char *path, int flags);
int close(int fd);
void *malloc(u64 len);
void free(void *p);
const char *strerror(int e);
int *__errno_location(void);
int clock_gettime(int clk, u64 *tp);
int getpid(void);
void exit_group(int code) __attribute__((noreturn));

#define AT_FDCWD (-100)
#define CLOCK_MONOTONIC 1

static void puts(const char *s) {
    u64 n = 0;
    while (s[n])
        n++;
    write(1, s, n);
}

static void putsn(u64 v) {
    char d[20];
    int i = 20;
    if (v == 0)
        d[--i] = '0';
    while (v > 0) {
        d[--i] = '0' + (char)(v % 10);
        v /= 10;
    }
    write(1, d + i, 20 - (u64)i);
}

int _start(void) {
    puts("cworld: hello from C on facilis\n");

    /* heap: malloc/free through cward over the brk region */
    unsigned int *arr = (unsigned int *)malloc(1000 * sizeof(unsigned int));
    if (arr == 0) {
        puts("cworld: malloc fail\n");
        exit_group(1);
    }
    for (u32 i = 0; i < 1000; i++)
        arr[i] = i * i;
    int ok = 1;
    for (u32 i = 0; i < 1000; i++)
        if (arr[i] != i * i)
            ok = 0;
    puts("cworld: malloc wr/rd ");
    puts(ok ? "ok\n" : "BAD\n");
    free(arr);

    /* openat direct path: read /bin/hello and report length */
    int fd = openat(AT_FDCWD, "/bin/hello", 0 /* O_RDONLY */);
    if (fd < 0) {
        puts("cworld: openat /bin/hello fail\n");
        exit_group(1);
    }
    char buf[64];
    i64_len n = read(fd, buf, sizeof(buf));
    puts("cworld: openat read ");
    putsn((u64)n);
    puts(" bytes\n");
    close(fd);

    /* errno convention through __errno_location */
    openat(AT_FDCWD, "/nope", 0);
    puts("cworld: open /nope errno=");
    putsn((u64)(*__errno_location()));
    puts(" (");
    puts(strerror(*__errno_location()));
    puts(")\n");

    /* clock_gettime + getpid */
    u64 ts[2] = {0, 0};
    clock_gettime(CLOCK_MONOTONIC, ts);
    puts("cworld: uptime ");
    putsn(ts[0]);
    puts(".");
    putsn(ts[1] / 1000000);
    puts("s, pid ");
    putsn((u64)getpid());
    puts("\n");

    puts("cworld: ok\n");
    exit_group(0);
    return 0;
}
