int printf(const char *fmt, ...);
int signal(int sig, void (*handler)(int));
void exit_group(int code) __attribute__((noreturn));

#define SIGILL 4

static void on_ill(int sig) {
    printf("cill: caught ill sig %d\n", sig);
    exit_group(0);
}

int _start(void) {
    signal(SIGILL, on_ill);
    __asm__ volatile("ud2");
    printf("cill: NOT REACHED\n");
    exit_group(0);
    return 0;
}
