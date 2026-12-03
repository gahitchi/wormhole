/* SPDX-License-Identifier: GPL-3.0-only */
#include <assert.h>
#include <stdint.h>
#include <string.h>
#include <stdio.h>
#include <d3d12.h>
static uint64_t mapped_base,mapped_bytes;
static const char *retail_mapping_error(uint64_t a,uint64_t n,uint64_t *checked){
    *checked=a; return a==mapped_base&&n==mapped_bytes?NULL:"unmapped";
}
static const char *retail_buffer_srv_record(const D3D12_RESOURCE_DESC *shape,uint64_t address,
                                            const D3D12_SHADER_RESOURCE_VIEW_DESC *view,uint32_t record[8]){
    const D3D12_BUFFER_SRV *v=&view->Buffer;
    const uint64_t limit=UINT64_C(1)<<48;
    if(!shape||shape->Dimension!=D3D12_RESOURCE_DIMENSION_BUFFER)return "resource-shape";
    UINT stride,alignment,control;
    if(view->Format==DXGI_FORMAT_R16_UINT){
        if(v->StructureByteStride||v->Flags)return "typed-format";
        stride=alignment=2;
        control=4u|(1u<<9)|(11u<<12)|(1u<<24);
    }else{
        stride=v->StructureByteStride;
        if(view->Format!=DXGI_FORMAT_UNKNOWN||v->Flags||!stride||stride%4||
           stride>D3D12_REQ_MULTI_ELEMENT_STRUCTURE_SIZE_IN_BYTES)return "structured-format";
        if(shape->Flags&D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE)return "srv-flags";
        alignment=4;
        control=0xfacu|(22u<<12)|(1u<<24);
    }
    const uint64_t width=shape->Width,bytes=(uint64_t)v->NumElements*stride;
    if(!v->NumElements||v->FirstElement>width/stride||
       bytes>width-v->FirstElement*stride)return "element-range";
    if(!address||address%alignment||address>=limit||width>limit-address)return "address-range";
    const uint64_t base=address+v->FirstElement*stride;
    uint64_t checked=base;
    const char *reason=retail_mapping_error(base,bytes,&checked);
    if(reason)return reason;
    const uint32_t words[8]={(uint32_t)base,(uint32_t)(base>>32)|(stride<<16),
                             v->NumElements,control,0,0,0,0};
    memcpy(record,words,sizeof(words));return NULL;
}
int main(void){
    const uint64_t address=0x9e00000200ull;
    D3D12_RESOURCE_DESC shape={.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=2048};
    D3D12_SHADER_RESOURCE_VIEW_DESC view={.ViewDimension=D3D12_SRV_DIMENSION_BUFFER,.Buffer={.NumElements=1,.StructureByteStride=2048}};
    uint32_t record[8],expected[8]={0x200,0x0800009e,1,0x01016fac};
    mapped_base=address;mapped_bytes=2048;
    assert(!retail_buffer_srv_record(&shape,address,&view,record));
    assert(!memcmp(expected,record,32));
    view.Buffer.StructureByteStride=12;view.Buffer.FirstElement=1;view.Buffer.NumElements=3;
    mapped_base+=12;mapped_bytes=36;expected[0]+=12;expected[1]=0x000c009e;expected[2]=3;
    assert(!retail_buffer_srv_record(&shape,address,&view,record));
    assert(!memcmp(expected,record,32));
    view.Format=DXGI_FORMAT_R16_UINT;view.Buffer.StructureByteStride=0;
    mapped_base=address+2;mapped_bytes=6;expected[0]=0x202;expected[1]=0x0002009e;expected[3]=0x0100b204;
    assert(!retail_buffer_srv_record(&shape,address,&view,record));
    assert(!memcmp(expected,record,32));
    view.Format=DXGI_FORMAT_UNKNOWN;view.Buffer.FirstElement=0;view.Buffer.NumElements=1;
    mapped_base=address;mapped_bytes=2048;
    for(unsigned i=0;i<11;i++){
        D3D12_SHADER_RESOURCE_VIEW_DESC bad=view;
        D3D12_RESOURCE_DESC desc=shape;
        uint64_t base=address;
        bad.Buffer.StructureByteStride=2048;
        switch(i){
            case 0:bad.Buffer.StructureByteStride=2049;break;
            case 1:bad.Buffer.StructureByteStride=6;break;
            case 2:bad.Buffer.StructureByteStride=0;break;
            case 3:bad.Buffer.NumElements=0;break;
            case 4:bad.Buffer.FirstElement=UINT64_MAX;break;
            case 5:bad.Buffer.Flags=D3D12_BUFFER_SRV_FLAG_RAW;break;
            case 6:base=(1ull<<48)-4;break;
            case 7:base++;break;
            case 8:base+=2048;break;
            case 9:desc.Flags=D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE;break;
            case 10:desc.Width=2047;break;
        }
        assert(retail_buffer_srv_record(&desc,base,&bad,record));
        assert(!memcmp(expected,record,32));
    }
    puts("PASS addressed structured full and subrange, legacy R16, 11 rejection cases, no writes on failure");
}
