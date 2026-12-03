/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_ALLOCATOR_CALLBACK_H
#define WH_ALLOCATOR_CALLBACK_H
#include <windows.h>
#include <stdint.h>
/* Borrowed callback/context metadata. No callback invocation ABI is assumed.
 * Native translation owns its command storage; allocator calls are externally
 * synchronized, as for Reset. */
typedef struct { uintptr_t callback,context; } WhAllocatorCallback;
static int wh_allocator_callback_set(WhAllocatorCallback *state,uintptr_t callback,
                                     uintptr_t context,int busy){
    MEMORY_BASIC_INFORMATION m;
    if(!state||busy||!callback||
       VirtualQuery((const void *)callback,&m,sizeof(m))!=sizeof(m)||
       m.State!=MEM_COMMIT||(m.Protect&PAGE_GUARD))return 0;
    DWORD p=m.Protect&0xff;
    if(p!=PAGE_EXECUTE&&p!=PAGE_EXECUTE_READ&&p!=PAGE_EXECUTE_READWRITE&&
       p!=PAGE_EXECUTE_WRITECOPY)return 0;
    state->callback=callback;state->context=context;
    return 1;
}
static int wh_allocator_native_storage(const WhAllocatorCallback *state,
                                       uintptr_t cursor,uintptr_t end){
    return !state->callback||(!cursor&&!end);
}
#endif
