int printf(const char *fmt, ...);

int add(a, b)
int a, b;
{
    return a + b;
}

int mix(x, y, s)
float x;
int y;
char *s;
{
    printf("%f %d %s\n", x, y, s);
    return y;
}

int defaults(p) int p; { return p + 1; }

int pick(arr, i)
int arr[];
int i;
{
    return arr[i];
}

int main(void) {
    int v[3] = {1, 2, 3};
    printf("%d %d\n", add(10, 20), defaults(41));
    mix(1.5, 7, "ok");
    printf("%d\n", pick(v, 2));
    return 0;
}
