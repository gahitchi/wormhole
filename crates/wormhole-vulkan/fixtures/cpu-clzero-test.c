/* SPDX-License-Identifier: GPL-3.0-only */
#include "../../../guest/cpu-clzero.h"
#include <stdio.h>
#include <string.h>
#define CHECK(x) do{if(!(x)){fprintf(stderr,"CLZERO control failed line %d\n",__LINE__);return 1;}}while(0)
int main(void){
    unsigned char *mem=VirtualAlloc(NULL,4096,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);
    CHECK(mem);
    unsigned char op[]={0x0f,0x01,0xfc};
    CONTEXT c={0};EXCEPTION_RECORD e={0};EXCEPTION_POINTERS p={&e,&c};
    c.Rip=(uintptr_t)op;c.Rax=(uintptr_t)(mem+71);c.EFlags=0x202;c.R10=123;
    e.ExceptionCode=EXCEPTION_ILLEGAL_INSTRUCTION;e.ExceptionAddress=op;
    memset(mem,0xa7,4096);
    CHECK(wh_clzero_handler(&p)==EXCEPTION_CONTINUE_EXECUTION);
    CHECK(c.Rip==(uintptr_t)op+3&&c.Rax==(uintptr_t)(mem+71)&&c.EFlags==0x202&&c.R10==123);
    for(unsigned i=0;i<4096;i++)CHECK(mem[i]==(i>=64&&i<128?0:0xa7));
    c.Rip=(uintptr_t)op;
    op[2]=0x0b;CHECK(wh_clzero_handler(&p)==EXCEPTION_CONTINUE_SEARCH&&c.Rip==(uintptr_t)op);op[2]=0xfc;
    e.ExceptionCode=EXCEPTION_BREAKPOINT;CHECK(wh_clzero_handler(&p)==EXCEPTION_CONTINUE_SEARCH);e.ExceptionCode=EXCEPTION_ILLEGAL_INSTRUCTION;
    DWORD old;CHECK(VirtualProtect(mem,4096,PAGE_READONLY,&old));
    CHECK(wh_clzero_handler(&p)==EXCEPTION_CONTINUE_SEARCH&&c.Rip==(uintptr_t)op);
    CHECK(VirtualProtect(mem,4096,PAGE_READWRITE,&old));
    CHECK(wh_clzero_install()&&wh_clzero_install());
    memset(mem,0xa7,4096);
    uintptr_t address=(uintptr_t)(mem+131);
    uint64_t before,after;
    __asm__ volatile("pushfq; popq %0; .byte 0x0f,0x01,0xfc; pushfq; popq %1"
        : "=&r"(before),"=&r"(after),"+a"(address)::"memory");
    CHECK(address==(uintptr_t)(mem+131)&&before==after);
    for(unsigned i=0;i<4096;i++)CHECK(mem[i]==(i>=128&&i<192?0:0xa7));
    CHECK(VirtualFree(mem,0,MEM_RELEASE));
    printf("V07 CPU_CLZERO PASS native=%d aligned_line=64 guards=1 flags=1 rejected=3\n",wh_clzero_cpu_supported());
    return 0;
}
