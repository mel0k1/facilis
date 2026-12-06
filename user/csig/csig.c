/* csig: signals on facilis - signal()/raise() through cward, delivery at
 * the syscall-return path, sigreturn via the cward trampoline. SIGUSR1 is
 * handled, SIGUSR2 is left default so the kernel terminates the task with
 * 128+12=140 and the shell reports it.
 */

int printf(const char *fmt, ...);
int puts(const char *s);
int signal(int sig, void (*handler)(int));
int raise(int sig);
int getpid(void);
void exit_group(int code) __attribute__((noreturn));

#define SIGUSR1 10
#define SIGUSR2 12

static void on_usr1(int sig) {
    printf("csig: sig %d handled\n", sig);
}

int _start(void) {
    int old = signal(SIGUSR1, on_usr1);
    printf("csig: pid %d old %d raising\n", getpid(), old);
    raise(SIGUSR1);
    printf("csig: back after usr1\n");
    signal(SIGUSR1, 0);
    raise(SIGUSR2);
    puts("csig: NOT REACHED");
    exit_group(0);
    return 0;
}
