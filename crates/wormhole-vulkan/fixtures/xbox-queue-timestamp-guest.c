/* SPDX-License-Identifier: GPL-3.0-only */
/* Retail slot-18 control. Requires a native session satisfying the existing
 * discrete heap policy. No real title or proprietary binary is needed. */
#include <windows.h>
#include <initguid.h>
#include <d3d12.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
static const GUID device11={0x5405c344,0xd457,0x444e,{0xb4,0xdd,0x23,0x66,0xe4,0x5a,0xee,0x39}};
typedef void (WINAPI *Slot)(void);
typedef HRESULT (WINAPI *Factory)(void *,const void *,const GUID *,void **);
typedef HRESULT (WINAPI *ConfigureVm)(void *);
typedef HRESULT (WINAPI *CreateQueue)(void *,const D3D12_COMMAND_QUEUE_DESC *,const GUID *,void **);
typedef HRESULT (WINAPI *ComputeQueue)(void *,const uint32_t *,const GUID *,void **);
typedef HRESULT (WINAPI *Frequency)(void *,UINT64 *);
typedef ULONG (WINAPI *Release)(void *);
#define METHOD(obj,index,type) ((type)(*(Slot **)(obj))[index])
#define CHECK(test) do{if(!(test)){fprintf(stderr,"timestamp control failed line %d\n",__LINE__);return 1;}}while(0)
int main(void){
    HMODULE dll=LoadLibraryW(L"d3d12_xs.dll");CHECK(dll);
    Factory create=(Factory)(Slot)GetProcAddress(dll,"D3D12XboxCreateDevice");
    ConfigureVm configure=(ConfigureVm)(Slot)GetProcAddress(dll,"D3D12ConfigureVirtualMemoryX");
    uint32_t vm[8]={0,1};
    CHECK(create&&configure&&configure(vm)==(HRESULT)0x10000000);
    uint32_t params[18]={[0]=0x20004,[2]=0x100000,[9]=1,[10]=1,[15]=0x20};
    void *dev=NULL;CHECK(create(NULL,params,&device11,&dev)==S_OK&&dev);
    UINT64 expected=0;
    for(unsigned i=0;i<6;i++){
        void *q=NULL;
        if(i<2){
            D3D12_COMMAND_QUEUE_DESC desc={.Type=i?D3D12_COMMAND_LIST_TYPE_COPY:D3D12_COMMAND_LIST_TYPE_DIRECT};
            CHECK(METHOD(dev,8,CreateQueue)(dev,&desc,&IID_ID3D12CommandQueue,&q)==S_OK&&q);
        }else{
            uint32_t desc[4]={D3D12_COMMAND_LIST_TYPE_COMPUTE,0,i-2,0};
            CHECK(METHOD(dev,48,ComputeQueue)(dev,desc,&IID_ID3D12CommandQueue,&q)==S_OK&&q);
        }
        UINT64 hz=0,repeat=UINT64_MAX;
        Frequency frequency=METHOD(q,18,Frequency);
        CHECK(frequency(q,NULL)==E_POINTER);
        CHECK(frequency(q,&hz)==S_OK&&hz);
        CHECK(frequency(q,&repeat)==S_OK&&repeat==hz);
        if(i==0)expected=hz;else CHECK(hz==expected);
        CHECK(!METHOD(q,2,Release)(q));
    }
    CHECK(!METHOD(dev,2,Release)(dev));
    printf("V07 RETAIL_TIMESTAMP_FREQUENCY PASS queues=6 hz=%llu\n",(unsigned long long)expected);
    return 0;
}
