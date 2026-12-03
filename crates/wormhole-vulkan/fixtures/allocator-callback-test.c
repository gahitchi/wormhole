/* SPDX-License-Identifier: GPL-3.0-only */
#include "../../../guest/allocator-callback.h"
#include <stdio.h>
#define CHECK(x) do{if(!(x)){fprintf(stderr,"allocator callback test failed line %d\n",__LINE__);return 1;}}while(0)
static volatile LONG called;
static void WINAPI callback(void){InterlockedIncrement(&called);}
static void WINAPI other(void){InterlockedIncrement(&called);}
int main(void){
    WhAllocatorCallback state={0};
    unsigned context=17;
    CHECK(wh_allocator_native_storage(&state,1,2));
    CHECK(wh_allocator_callback_set(&state,(uintptr_t)&callback,(uintptr_t)&context,0));
    CHECK(state.callback==(uintptr_t)&callback&&state.context==(uintptr_t)&context);
    CHECK(wh_allocator_native_storage(&state,0,0));
    CHECK(!wh_allocator_native_storage(&state,1,0));
    CHECK(!wh_allocator_native_storage(&state,0,1));
    CHECK(!wh_allocator_callback_set(&state,(uintptr_t)&other,0,1));
    CHECK(!wh_allocator_callback_set(&state,0,0,0));
    CHECK(!wh_allocator_callback_set(&state,(uintptr_t)&context,0,0));
    CHECK(state.callback==(uintptr_t)&callback&&state.context==(uintptr_t)&context);
    CHECK(wh_allocator_callback_set(&state,(uintptr_t)&other,0,0));
    CHECK(state.callback==(uintptr_t)&other&&!state.context&&!called&&context==17);
    puts("V07 ALLOCATOR CALLBACK STATE PASS retained=1 replacement=1 invalid=3 packet_rejected=2 invoked=0");
    return 0;
}
