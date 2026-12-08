/* Minimal setjmp. The jmp_buf layout is platform-defined; it is only
   ever filled and consumed by libc, so an opaque byte buffer is enough.
   Note: a longjmp back across frames this compiler emitted relies on the
   callee-saved register conventions holding — fine for ordinary use. */
#ifndef _INLINECC_SETJMP_H
#define _INLINECC_SETJMP_H

#if defined(__APPLE__)
typedef long jmp_buf[37];
#else
typedef long jmp_buf[64];
#endif

int setjmp(jmp_buf env);
_Noreturn void longjmp(jmp_buf env, int val);

#endif