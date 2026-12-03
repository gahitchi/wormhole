/* SPDX-License-Identifier: GPL-3.0-only */
/* Only invoke known artificial signatures in the generated synthetic DLL.
 * Never run this executable against actual XMem. */
#include <windows.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include "bridge-original-exports.h"
typedef void (WINAPI *Slot)(void);
typedef uint64_t (WINAPI *Call)(uint64_t,uint64_t,uint64_t,uint64_t,uint64_t,uint64_t);
int main(void){
    HMODULE real=LoadLibraryW(L"wh_actual_xmem.dll"),bridge=LoadLibraryW(L"xmem.dll");
    if(!real||!bridge||real==bridge)return 1;
    unsigned count=0;
    for(unsigned i=0;i<sizeof(original_exports)/sizeof(original_exports[0]);i++){
        const char *name=original_exports[i].name;
        WORD ordinal=(WORD)original_exports[i].ordinal;
        if(!strcmp(name,"XMemVirtualAlloc"))continue;
        FARPROC p=GetProcAddress(bridge,name),q=GetProcAddress(real,name);
        if(!p||!q||GetProcAddress(bridge,MAKEINTRESOURCEA(ordinal))!=p||
           GetProcAddress(real,MAKEINTRESOURCEA(ordinal))!=q){
            fprintf(stderr,"V07 SYNTHETIC FORWARD RESOLVE FAIL name=%s ordinal=%u error=%lu\n",
                    name,(unsigned)ordinal,(unsigned long)GetLastError());return 1;
        }
        Call call=(Call)(Slot)p,original=(Call)(Slot)q;
        /* Four register args and two stack args, with high bits set. */
        const uint64_t a=UINT64_C(0x1020304050607080),b=UINT64_C(0x1234567887654321),
            c=3,d=4,e=UINT64_C(0x0123456789abcdef),f=UINT64_C(0xfedcba9876543210);
        const uint64_t expected=ordinal+a+3*b+5*c+7*d+11*e+13*f;
        if(call(a,b,c,d,e,f)!=expected||original(a,b,c,d,e,f)!=expected){
            fprintf(stderr,"V07 SYNTHETIC FORWARD CALL FAIL name=%s ordinal=%u\n",name,(unsigned)ordinal);
            return 1;
        }
        count++;
    }
    printf("V07 FULL SYNTHETIC XMEM CALL PASS symbols=%u args=6\n",count);
    FreeLibrary(bridge);FreeLibrary(real);
    return count==52?0:1;
}
