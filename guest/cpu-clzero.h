/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_CPU_CLZERO_H
#define WH_CPU_CLZERO_H
#include <windows.h>
#include <stdint.h>
#include <cpuid.h>

/* AMD CLZERO zeroes the entire 64-byte cache line containing RAX.
 * Ordinary stores are stronger ordered than CLZERO's streaming stores.
 * Only admit an exact unprefixed opcode and committed writable memory.
 * Do not change protection or advance RIP for unrelated exceptions.
 * As with native stores, concurrent unmapping/protection changes are
 * not supported by this narrow compatibility path. */
static int wh_clzero_cpu_supported(void){
    unsigned a,b,c,d;
    if(__get_cpuid_max(0x80000000u,NULL)<0x80000008u)return 0;
    __cpuid(0x80000008u,a,b,c,d);
    return (b&1u)!=0;
}
static int wh_clzero_writable(uintptr_t start){
    MEMORY_BASIC_INFORMATION m;
    if(!start||start>UINTPTR_MAX-63||VirtualQuery((void *)start,&m,sizeof(m))!=sizeof(m))return 0;
    uintptr_t base=(uintptr_t)m.BaseAddress;
    DWORD p=m.Protect;
    if(m.State!=MEM_COMMIT||(p&PAGE_GUARD)||start<base)return 0;
    p&=0xff;
    return (p==PAGE_READWRITE||p==PAGE_WRITECOPY||p==PAGE_EXECUTE_READWRITE||p==PAGE_EXECUTE_WRITECOPY)
        &&start-base<=m.RegionSize&&m.RegionSize-(start-base)>=64;
}
static LONG CALLBACK wh_clzero_handler(EXCEPTION_POINTERS *p){
    if(!p||!p->ExceptionRecord||!p->ContextRecord)return EXCEPTION_CONTINUE_SEARCH;
    EXCEPTION_RECORD *e=p->ExceptionRecord;CONTEXT *c=p->ContextRecord;
    if(e->ExceptionCode!=EXCEPTION_ILLEGAL_INSTRUCTION||e->ExceptionFlags||
       (uintptr_t)e->ExceptionAddress!=c->Rip||c->Rip>UINT64_MAX-3)return EXCEPTION_CONTINUE_SEARCH;
    unsigned char op[3];SIZE_T n=0;
    if(!ReadProcessMemory(GetCurrentProcess(),(const void *)(uintptr_t)c->Rip,op,sizeof(op),&n)
       ||n!=sizeof(op)||op[0]!=0x0f||op[1]!=0x01||op[2]!=0xfc)return EXCEPTION_CONTINUE_SEARCH;
    uintptr_t line=(uintptr_t)c->Rax&~(uintptr_t)63;
    if(!wh_clzero_writable(line))return EXCEPTION_CONTINUE_SEARCH;
    volatile uint64_t *words=(volatile uint64_t *)line;
    for(unsigned i=0;i<8;i++)words[i]=0;
    c->Rip+=3;
    return EXCEPTION_CONTINUE_EXECUTION;
}
static INIT_ONCE wh_clzero_once=INIT_ONCE_STATIC_INIT;
static BOOL CALLBACK wh_clzero_init(PINIT_ONCE once,PVOID arg,PVOID *context){
    (void)once;(void)arg;(void)context;
    if(wh_clzero_cpu_supported())return TRUE;
    /* A VEH is process-global. Pin its containing module before registration
     * so guest COM/device release cannot leave a dangling callback. */
    HMODULE module=NULL;
    if(!GetModuleHandleExA(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS|GET_MODULE_HANDLE_EX_FLAG_PIN,
        (LPCSTR)(uintptr_t)&wh_clzero_handler,&module))return FALSE;
    return AddVectoredExceptionHandler(1,wh_clzero_handler)!=NULL;
}
static int wh_clzero_install(void){
    return InitOnceExecuteOnce(&wh_clzero_once,wh_clzero_init,NULL,NULL)!=0;
}
#endif
