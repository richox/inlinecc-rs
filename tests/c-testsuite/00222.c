int printf(const char *fmt, ...);

struct W { int a; int s[]; };
struct V { struct W w; int tail; };

int main(void) {
    struct W w = {1, {2, 3, 4}};
    struct V v = {{7, {8, 9}}, 5};
    printf("%d %d %d %d %d %d\n", w.a, w.s[0], w.s[2], v.w.a, v.w.s[1], v.tail);
    return 0;
}
