/* SPDX-License-Identifier: GPL-3.0-only */
/* Metadata-only public ABI test. No native-host, device, shaders or title. */
#include <windows.h>
#include <initguid.h>
#include <d3d12.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
typedef void (WINAPI *Slot)(void);
typedef HRESULT (WINAPI *Serialize)(const D3D12_VERSIONED_ROOT_SIGNATURE_DESC *,ID3DBlob **,ID3DBlob **);
#define CHECK(x) do{if(!(x)){fprintf(stderr,"MVP SERIALIZER failure line=%d\n",__LINE__);return 1;}}while(0)
static uint32_t word(const unsigned char *p){
    return (uint32_t)p[0]|((uint32_t)p[1]<<8)|((uint32_t)p[2]<<16)|((uint32_t)p[3]<<24);
}
static int check_blob(ID3DBlob *b,UINT version,UINT reg,UINT space,UINT values){
    const unsigned char *p=b->lpVtbl->GetBufferPointer(b);
    SIZE_T n=b->lpVtbl->GetBufferSize(b);
    if(!p||n<44||n>1048576||memcmp(p,"DXBC",4)||word(p+24)!=n)return 0;
    uint32_t count=word(p+28);if(!count||count>(n-32)/4)return 0;
    for(uint32_t i=0;i<count;i++){
        uint32_t off=word(p+32+4*i);
        if(off>n-8)return 0;
        uint32_t len=word(p+off+4);
        if(len>n-off-8)return 0;
        if(memcmp(p+off,"RTS0",4))continue;
        const unsigned char *r=p+off+8;
        if(len<24||word(r)!=version||word(r+4)!=1||word(r+12)!=0||word(r+20)!=0)return 0;
        uint32_t at=word(r+8);
        if(at<24||at>len-12||word(r+at)!=1||word(r+at+4)!=D3D12_SHADER_VISIBILITY_PIXEL)return 0;
        uint32_t body=word(r+at+8);
        return body>=24&&body<=len-12&&word(r+body)==reg&&word(r+body+4)==space&&word(r+body+8)==values;
    }
    return 0;
}
int main(void){
    HMODULE m=LoadLibraryW(L"d3d12_xs_native_ordinal.dll");CHECK(m);
    FARPROC by_name=GetProcAddress(m,"D3D12SerializeVersionedRootSignature");
    CHECK(by_name&&by_name==GetProcAddress(m,MAKEINTRESOURCEA(11)));
    Serialize serialize=(Serialize)(Slot)by_name;
    ID3DBlob *blob=NULL,*error=NULL;
    D3D12_VERSIONED_ROOT_SIGNATURE_DESC d={0};
    D3D12_ROOT_PARAMETER p={0};
    p.ParameterType=D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS;
    p.ShaderVisibility=D3D12_SHADER_VISIBILITY_PIXEL;
    p.Constants=(D3D12_ROOT_CONSTANTS){3,2,5};
    d.Version=D3D_ROOT_SIGNATURE_VERSION_1_0;
    d.Desc_1_0=(D3D12_ROOT_SIGNATURE_DESC){1,&p,0,NULL,D3D12_ROOT_SIGNATURE_FLAG_NONE};
    CHECK(SUCCEEDED(serialize(&d,&blob,&error))&&blob&&!error);
    CHECK(check_blob(blob,1,3,2,5));
    CHECK(blob->lpVtbl->Release(blob)==0);blob=NULL;
    D3D12_ROOT_PARAMETER1 p1={0};
    p1.ParameterType=p.ParameterType;p1.ShaderVisibility=p.ShaderVisibility;
    p1.Constants=(D3D12_ROOT_CONSTANTS){9,4,7};
    d.Version=D3D_ROOT_SIGNATURE_VERSION_1_1;
    d.Desc_1_1=(D3D12_ROOT_SIGNATURE_DESC1){1,&p1,0,NULL,D3D12_ROOT_SIGNATURE_FLAG_NONE};
    CHECK(SUCCEEDED(serialize(&d,&blob,&error))&&blob&&!error);
    CHECK(check_blob(blob,2,9,4,7));
    CHECK(blob->lpVtbl->Release(blob)==0);blob=NULL;
    CHECK(serialize(NULL,&blob,&error)==E_INVALIDARG&&!blob&&!error);
    CHECK(serialize(&d,NULL,&error)==E_POINTER&&!error);
    CHECK(serialize(&d,&blob,&blob)==E_INVALIDARG&&!blob);
    d.Version=(D3D_ROOT_SIGNATURE_VERSION)99;
    CHECK(FAILED(serialize(&d,&blob,&error))&&!blob);
    if(error)error->lpVtbl->Release(error);
    FreeLibrary(m);
    puts("MVP SERIALIZER PASS ordinal=11 versions=2 invalid=4 desktop_devices=0");
    return 0;
}
