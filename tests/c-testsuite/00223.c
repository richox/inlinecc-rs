int printf(const char *fmt, ...);

typedef unsigned int u32;

u32 crc_step(u32 crc, unsigned char ch, const u32 *tab) {
    return (crc << 8) ^ tab[(crc >> 24) ^ ch];
}

int main(void) {
    u32 x = 0xdeadbeef;
    printf("%08x %08x\n", x >> 24, x << 8);
    unsigned long long big = 0x1122334455667788ull;
    printf("%016llx\n", big >> 32);
    u32 tab[2] = {0x77073096, 0xee0e612c};
    printf("%08x\n", crc_step(0xffffffff, 'a', tab) ^ 0xffffffff);
    return 0;
}
