/* cstdio: buffered stdio test over cward - printf family, snprintf,
 * puts/putchar, fgets from stdin.
 */

typedef unsigned long u64;

typedef struct FILE FILE;
extern FILE *stdout;
extern FILE *stdin;

int printf(const char *fmt, ...);
int snprintf(char *dst, unsigned long n, const char *fmt, ...);
int puts(const char *s);
int putchar(int c);
char *fgets(char *dst, int n, FILE *f);
unsigned long strlen(const char *s);
void exit_group(int code) __attribute__((noreturn));

int _start(void) {
    printf("cstdio: dec %d neg %i hex %x HEX %X oct %o u %u\n", 42, -7, 255, 255, 64, 4000000000u);
    printf("cstdio: pad [%5d][%-5d][%05d][%.3s]\n", 42, 42, 42, "hello");
    printf("cstdio: long %ld %lu ptr %p\n", -123456789012345L, 18446744073709551615UL, (void *)0x400000);

    char buf[64];
    int n = snprintf(buf, sizeof(buf), "x=%d y=%s z=%c w=%05d", 7, "str", 'Z', 42);
    printf("cstdio: snprintf %d [%s] len %d\n", n, buf, (int)strlen(buf));

    puts("cstdio: puts ok");
    putchar('K');
    putchar('\n');

    printf("cstdio: line?\n");
    char line[64];
    char *got = fgets(line, sizeof(line), stdin);
    if (got)
        printf("cstdio: fgets got [%s]", line);
    else
        printf("cstdio: fgets fail\n");

    printf("cstdio: ok\n");
    exit_group(0);
    return 0;
}
