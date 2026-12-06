int printf(const char *fmt, ...);
int signal(int sig, void (*handler)(int));
void exit_group(int code) __attribute__((noreturn));

#define SIGSEGV 11

static void on_segv(int sig) {
    printf("csgv: caught segv sig %d\n", sig);
    exit_group(0);
}

int _start(void) {
    signal(SIGSEGV, on_segv);
    volatile int *p = (volatile int *)0;
    *p = 1;
    printf("csgv: NOT REACHED\n");
    exit_group(0);
    return 0;
}
