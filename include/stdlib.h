/* Minimal stdlib: extern declarations only. */
#ifndef _INLINECC_STDLIB_H
#define _INLINECC_STDLIB_H

#include <stddef.h>

#define EXIT_SUCCESS 0
#define EXIT_FAILURE 1
#define RAND_MAX 2147483647
#define MB_CUR_MAX 6

_Noreturn void exit(int status);
_Noreturn void _Exit(int status);
_Noreturn void abort(void);
int atexit(void (*func)(void));
_Noreturn void quick_exit(int status);
int at_quick_exit(void (*func)(void));

void *malloc(unsigned long size);
void *calloc(unsigned long n, unsigned long size);
void *realloc(void *ptr, unsigned long size);
void free(void *ptr);

int abs(int n);
long labs(long n);
long long llabs(long long n);
typedef struct {
  int quot;
  int rem;
} div_t;
typedef struct {
  long quot;
  long rem;
} ldiv_t;
typedef struct {
  long long quot;
  long long rem;
} lldiv_t;
div_t div(int n, int d);
ldiv_t ldiv(long n, long d);
lldiv_t lldiv(long long n, long long d);

int atoi(const char *s);
long atol(const char *s);
long long atoll(const char *s);
double atof(const char *s);
long strtol(const char *s, char **end, int base);
unsigned long strtoul(const char *s, char **end, int base);
long long strtoll(const char *s, char **end, int base);
unsigned long long strtoull(const char *s, char **end, int base);
double strtod(const char *s, char **end);
float strtof(const char *s, char **end);
long double strtold(const char *s, char **end);

int rand(void);
void srand(unsigned int seed);

void qsort(void *base, unsigned long n, unsigned long size,
           int (*cmp)(const void *, const void *));
void *bsearch(const void *key, const void *base, unsigned long n,
              unsigned long size, int (*cmp)(const void *, const void *));

char *getenv(const char *name);
int system(const char *cmd);

int mblen(const char *s, unsigned long n);
int mbtowc(int *out, const char *s, unsigned long n);
int wctomb(char *out, int c);
unsigned long mbstowcs(int *dst, const char *src, unsigned long n);
unsigned long wcstombs(char *dst, const int *src, unsigned long n);

#endif