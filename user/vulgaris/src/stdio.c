/* cward stdio: buffered printf/fgets over the raw write/read syscalls.
 *
 * stdout is line-buffered (flush on '\n', on overflow, and before reads),
 * stderr is unbuffered, stdin is pull-buffered through a 256-byte ring
 * filled by read(). Everything links against libcward.a's Rust side.
 */

#include <stdarg.h>

typedef unsigned long u64;
typedef long i64;
typedef unsigned int u32;

typedef struct FILE {
    int fd;
    int mode;
} FILE;

static FILE f_stdout = {1, 0};
static FILE f_stderr = {2, 1};
static FILE f_stdin = {0, 2};

FILE *stdout = &f_stdout;
FILE *stderr = &f_stderr;
FILE *stdin = &f_stdin;

static char outbuf[1024];
static unsigned outlen = 0;

static char inbuf[256];
static unsigned inpos = 0;
static unsigned inlen = 0;

extern i64 write(int fd, const void *buf, u64 len);
extern i64 read(int fd, void *buf, u64 len);
extern unsigned long strlen(const char *s);
extern int *__errno_location(void);

static int flush_out(void) {
    if (outlen == 0)
        return 0;
    i64 r = write(1, outbuf, outlen);
    outlen = 0;
    return r < 0 ? -1 : 0;
}

int fflush(FILE *f) {
    if (f == 0 || f->mode == 0)
        return flush_out();
    return 0;
}

static int emit(FILE *f, const char *s, unsigned n) {
    if (f->mode == 1) {
        i64 r = write(f->fd, s, n);
        return r < 0 ? -1 : (int)r;
    }
    for (unsigned i = 0; i < n; i++) {
        if (outlen >= sizeof(outbuf))
            flush_out();
        outbuf[outlen++] = s[i];
        if (s[i] == '\n')
            flush_out();
    }
    return (int)n;
}

int fputs(const char *s, FILE *f) {
    return emit(f, s, (unsigned)strlen(s));
}

int puts(const char *s) {
    emit(stdout, s, (unsigned)strlen(s));
    emit(stdout, "\n", 1);
    return 0;
}

int putchar(int c) {
    char b = (char)c;
    emit(stdout, &b, 1);
    return (unsigned char)c;
}

unsigned long fwrite(const void *p, unsigned long sz, unsigned long n, FILE *f) {
    if (sz == 0 || n == 0)
        return 0;
    emit(f, p, (unsigned)(sz * n));
    return n;
}

static int in_fill(void) {
    flush_out();
    inpos = 0;
    i64 r = read(0, inbuf, sizeof(inbuf));
    if (r <= 0) {
        inlen = 0;
        return -1;
    }
    inlen = (unsigned)r;
    return 0;
}

int fgetc(FILE *f) {
    if (f->mode != 2) {
        *__errno_location() = 9;
        return -1;
    }
    if (inpos >= inlen && in_fill() < 0)
        return -1;
    return (unsigned char)inbuf[inpos++];
}

int getchar(void) {
    return fgetc(stdin);
}

unsigned long fread(void *p, unsigned long sz, unsigned long n, FILE *f) {
    if (f->mode != 2 || sz == 0 || n == 0)
        return 0;
    char *dst = p;
    unsigned long want = sz * n;
    unsigned long total = 0;
    while (total < want) {
        i64 r = read(f->fd, dst + total, want - total);
        if (r <= 0)
            break;
        total += (unsigned long)r;
    }
    return total / sz;
}

char *fgets(char *dst, int n, FILE *f) {
    if (f->mode != 2 || n < 1)
        return 0;
    int i = 0;
    while (i < n - 1) {
        int c = fgetc(f);
        if (c < 0)
            break;
        dst[i++] = (char)c;
        if (c == '\n')
            break;
    }
    if (i == 0)
        return 0;
    dst[i] = 0;
    return dst;
}

/* ---- formatter ---- */

static const char digs_low[] = "0123456789abcdef";
static const char digs_up[] = "0123456789ABCDEF";

static int utoa(u64 v, unsigned base, int upper, char *out) {
    char tmp[24];
    int k = 0;
    if (v == 0)
        tmp[k++] = '0';
    while (v > 0) {
        tmp[k++] = (upper ? digs_up : digs_low)[v % base];
        v /= base;
    }
    for (int i = 0; i < k; i++)
        out[i] = tmp[k - 1 - i];
    out[k] = 0;
    return k;
}

typedef struct {
    char *buf;
    unsigned cap;
    unsigned len;
} sbuf;

static void sb_put(sbuf *b, const char *s, unsigned n) {
    for (unsigned i = 0; i < n; i++) {
        if (b->len + 1 < b->cap)
            b->buf[b->len] = s[i];
        b->len++;
    }
}

static void sb_pad(sbuf *b, char c, int n) {
    for (int i = 0; i < n; i++)
        sb_put(b, &c, 1);
}

/* flags: '-' left, '0' zero-pad; width; precision; length l/ll/h/hh/z;
 * conversions d i u x X o p c s % */
static int fmt_run(sbuf *b, const char *fmt, va_list ap) {
    for (const char *p = fmt; *p; p++) {
        if (*p != '%') {
            sb_put(b, p, 1);
            continue;
        }
        p++;
        int left = 0;
        int zero = 0;
        while (*p == '-' || *p == '0') {
            if (*p == '-')
                left = 1;
            else
                zero = 1;
            p++;
        }
        int width = 0;
        while (*p >= '0' && *p <= '9') {
            width = width * 10 + (*p - '0');
            p++;
        }
        int prec = -1;
        if (*p == '.') {
            p++;
            prec = 0;
            while (*p >= '0' && *p <= '9') {
                prec = prec * 10 + (*p - '0');
                p++;
            }
        }
        int lcount = 0;
        int hcount = 0;
        int zmod = 0;
        while (*p == 'l') {
            lcount++;
            p++;
        }
        while (*p == 'h') {
            hcount++;
            p++;
        }
        if (*p == 'z') {
            zmod = 1;
            p++;
        }
        char conv = *p;
        if (conv == 0)
            break;
        if (conv == '%') {
            sb_put(b, "%", 1);
            continue;
        }
        if (conv == 'c') {
            char c = (char)va_arg(ap, int);
            int pad = width - 1;
            if (!left && pad > 0)
                sb_pad(b, ' ', pad);
            sb_put(b, &c, 1);
            if (left && pad > 0)
                sb_pad(b, ' ', pad);
            continue;
        }
        if (conv == 's') {
            const char *s = va_arg(ap, const char *);
            if (s == 0)
                s = "(null)";
            unsigned sl = (unsigned)strlen(s);
            if (prec >= 0 && (int)sl > prec)
                sl = (unsigned)prec;
            int pad = width - (int)sl;
            if (!left && pad > 0)
                sb_pad(b, ' ', pad);
            sb_put(b, s, sl);
            if (left && pad > 0)
                sb_pad(b, ' ', pad);
            continue;
        }
        int neg = 0;
        char digits[24];
        int dn = 0;
        unsigned base = 10;
        int upper = 0;
        if (conv == 'd' || conv == 'i') {
            long v;
            if (lcount >= 1 || zmod)
                v = va_arg(ap, long);
            else if (hcount == 1)
                v = (short)va_arg(ap, int);
            else if (hcount >= 2)
                v = (signed char)va_arg(ap, int);
            else
                v = va_arg(ap, int);
            neg = v < 0;
            u64 uv = neg ? (u64)(-(v + 1)) + 1 : (u64)v;
            dn = utoa(uv, 10, 0, digits);
        } else if (conv == 'u' || conv == 'x' || conv == 'X' || conv == 'o') {
            u64 uv;
            if (lcount >= 1 || zmod)
                uv = va_arg(ap, u64);
            else if (hcount == 1)
                uv = (unsigned short)va_arg(ap, unsigned);
            else if (hcount >= 2)
                uv = (unsigned char)va_arg(ap, unsigned);
            else
                uv = va_arg(ap, unsigned);
            base = (conv == 'x' || conv == 'X') ? 16 : (conv == 'o' ? 8 : 10);
            upper = conv == 'X';
            dn = utoa(uv, base, upper, digits);
        } else if (conv == 'p') {
            u64 uv = (u64)va_arg(ap, void *);
            digits[0] = '0';
            digits[1] = 'x';
            dn = 2 + utoa(uv, 16, 0, digits + 2);
        } else {
            sb_put(b, "%", 1);
            sb_put(b, &conv, 1);
            continue;
        }
        int zpad = 0;
        if (prec >= 0 && dn < prec)
            zpad = prec - dn;
        int pad = width - (dn + zpad + (neg ? 1 : 0));
        if (!left && pad > 0 && zero && prec < 0) {
            zpad += pad;
            pad = 0;
        }
        if (!left && pad > 0)
            sb_pad(b, ' ', pad);
        if (neg)
            sb_put(b, "-", 1);
        sb_pad(b, '0', zpad);
        sb_put(b, digits, (unsigned)dn);
        if (left && pad > 0)
            sb_pad(b, ' ', pad);
    }
    return (int)b->len;
}

static char pbuf[1024];

int vsnprintf(char *dst, unsigned long n, const char *fmt, va_list ap) {
    sbuf b = {dst, (unsigned)(n ? n : 1), 0};
    int r = fmt_run(&b, fmt, ap);
    if (n > 0)
        dst[b.len < n ? b.len : n - 1] = 0;
    return r;
}

int vsprintf(char *dst, const char *fmt, va_list ap) {
    return vsnprintf(dst, (unsigned long)-1, fmt, ap);
}

int snprintf(char *dst, unsigned long n, const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    int r = vsnprintf(dst, n, fmt, ap);
    va_end(ap);
    return r;
}

int sprintf(char *dst, const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    int r = vsnprintf(dst, (unsigned long)-1, fmt, ap);
    va_end(ap);
    return r;
}

int vfprintf(FILE *f, const char *fmt, va_list ap) {
    sbuf b = {pbuf, sizeof(pbuf), 0};
    int r = fmt_run(&b, fmt, ap);
    emit(f, pbuf, b.len < sizeof(pbuf) ? b.len : (unsigned)(sizeof(pbuf) - 1));
    return r;
}

int fprintf(FILE *f, const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    int r = vfprintf(f, fmt, ap);
    va_end(ap);
    return r;
}

int vprintf(const char *fmt, va_list ap) {
    return vfprintf(stdout, fmt, ap);
}

int printf(const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    int r = vfprintf(stdout, fmt, ap);
    va_end(ap);
    return r;
}
