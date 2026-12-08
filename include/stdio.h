/* Minimal stdio: extern declarations only, no SDK includes, no builtins. */
#ifndef _INLINECC_STDIO_H
#define _INLINECC_STDIO_H

typedef struct _IO_FILE FILE;

/* macOS exports the variables under these names; `stdin` &co. are macros
   in the system headers. */
#if defined(__APPLE__)
extern FILE *__stdinp;
extern FILE *__stdoutp;
extern FILE *__stderrp;
#define stdin __stdinp
#define stdout __stdoutp
#define stderr __stderrp
#else
extern FILE *stdin;
extern FILE *stdout;
extern FILE *stderr;
#endif

#ifndef NULL
#define NULL ((void *)0)
#endif

#define EOF (-1)
#define SEEK_SET 0
#define SEEK_CUR 1
#define SEEK_END 2
#define BUFSIZ 8192
#define FILENAME_MAX 4096
#define FOPEN_MAX 16
#define TMP_MAX 10000
#define L_tmpnam 32

typedef struct {
  long long __opaque[8];
} fpos_t;

int printf(const char *fmt, ...);
int fprintf(FILE *stream, const char *fmt, ...);
int sprintf(char *buf, const char *fmt, ...);
int snprintf(char *buf, unsigned long n, const char *fmt, ...);
int vsprintf(char *buf, const char *fmt, char *ap);
int vsnprintf(char *buf, unsigned long n, const char *fmt, char *ap);
int vprintf(const char *fmt, char *ap);
int vfprintf(FILE *stream, const char *fmt, char *ap);
int scanf(const char *fmt, ...);
int fscanf(FILE *stream, const char *fmt, ...);
int sscanf(const char *s, const char *fmt, ...);
int vfscanf(FILE *stream, const char *fmt, char *ap);
int vsscanf(const char *s, const char *fmt, char *ap);

int puts(const char *s);
int putchar(int c);
int getchar(void);
int getc(FILE *stream);
int fgetc(FILE *stream);
int ungetc(int c, FILE *stream);
int putc(int c, FILE *stream);
int fputc(int c, FILE *stream);
char *fgets(char *s, int n, FILE *stream);
int fputs(const char *s, FILE *stream);

FILE *fopen(const char *path, const char *mode);
/* POSIX extensions to <stdio.h>. */
FILE *fdopen(int fd, const char *mode);
int fileno(FILE *stream);
int fseeko(FILE *stream, long long offset, int whence);
long long ftello(FILE *stream);
int getw(FILE *stream);
int putw(int w, FILE *stream);
FILE *freopen(const char *path, const char *mode, FILE *stream);
FILE *tmpfile(void);
char *tmpnam(char *s);
int fclose(FILE *stream);
int fflush(FILE *stream);
unsigned long fread(void *ptr, unsigned long size, unsigned long n,
                    FILE *stream);
unsigned long fwrite(const void *ptr, unsigned long size, unsigned long n,
                     FILE *stream);
int fseek(FILE *stream, long offset, int whence);
long ftell(FILE *stream);
void rewind(FILE *stream);
int fgetpos(FILE *stream, fpos_t *pos);
int fsetpos(FILE *stream, const fpos_t *pos);
int feof(FILE *stream);
int ferror(FILE *stream);
void clearerr(FILE *stream);
void perror(const char *s);
int remove(const char *path);
int rename(const char *from, const char *to);

void setbuf(FILE *stream, char *buf);
int setvbuf(FILE *stream, char *buf, int mode, unsigned long size);
#define _IOFBF 0
#define _IOLBF 1
#define _IONBF 2

#endif