/* SPDX-License-Identifier: GPL-3.0-only
 * Independent C producer for the replaceable wire bridge.
 * Can be compiled as a PE guest; does not implement any Xbox export.
 */
#include "wire-v1.h"
#include <stdio.h>
#include <stdlib.h>

static int write_word(FILE *out, uint32_t word) {
    unsigned char b[4] = {
        (unsigned char)word, (unsigned char)(word >> 8),
        (unsigned char)(word >> 16), (unsigned char)(word >> 24)
    };
    return fwrite(b, 1, sizeof(b), out) == sizeof(b);
}

int main(int argc, char **argv) {
    static const uint32_t records[][8] = {
        {WH_ALLOC,1,256,0,0,0,0,0}, {WH_ALIAS,2,1,0,256,0,0,0},
        {WH_ALLOC,3,256,0,0,0,0,0}, {WH_ALLOC,4,256,0,0,0,0,0},
        {WH_FILL,1,0,256,0xfffffffeu,0,0,0},
        {WH_DISPATCH,2,0,256,0x80008500u,0xbf810000u,0,0},
        {WH_COPY,2,0,3,0,256,0,0},
        {WH_DISPATCH,3,0,256,0x8000c100u,0xbf810000u,0,0},
        {WH_DISPATCH,3,0,256,0x80008500u,0xbf810000u,0,0},
        {WH_DRAW,4,0,8,8,0xff00ff00u,0,0},
        {WH_READ,1,0,256,0,0,0,0}, {WH_READ,3,0,256,0,0,0,0},
        {WH_READ,4,0,256,0,0,0,0}
    };
    const size_t count = sizeof(records) / sizeof(records[0]);
    if (argc != 2) { fprintf(stderr, "usage: guest WIRE_FILE\n"); return EXIT_FAILURE; }
    FILE *out = fopen(argv[1], "wb");
    if (!out) { perror("fopen"); return EXIT_FAILURE; }
    int ok = write_word(out, WH_MAGIC) && write_word(out, WH_VERSION) &&
        write_word(out, (uint32_t)count);
    for (size_t i = 0; ok && i < count; ++i)
        for (size_t j = 0; ok && j < 8; ++j) ok = write_word(out, records[i][j]);
    if (fclose(out) != 0) ok = 0;
    return ok ? EXIT_SUCCESS : EXIT_FAILURE;
}
