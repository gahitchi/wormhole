/* SPDX-License-Identifier: GPL-3.0-only */
#include <stdint.h>
#include <string.h>
#include <assert.h>
#include <stdio.h>
#include <d3d12.h>
static unsigned retail_typed_format(DXGI_FORMAT format,unsigned *bytes,unsigned *components){
    switch((unsigned)format){
    case 2: *bytes=16;*components=4;return 77;
    case 3: *bytes=16;*components=4;return 75;
    case 4: *bytes=16;*components=4;return 76;
    case 10: *bytes=8;*components=4;return 71;
    case 11: *bytes=8;*components=4;return 65;
    case 12: *bytes=8;*components=4;return 69;
    case 13: *bytes=8;*components=4;return 66;
    case 14: *bytes=8;*components=4;return 70;
    case 16: *bytes=8;*components=2;return 64;
    case 17: *bytes=8;*components=2;return 62;
    case 18: *bytes=8;*components=2;return 63;
    case 28: *bytes=4;*components=4;return 56;
    case 29: *bytes=4;*components=4;return 130;
    case 30: *bytes=4;*components=4;return 60;
    case 31: *bytes=4;*components=4;return 57;
    case 32: *bytes=4;*components=4;return 61;
    case 34: *bytes=4;*components=2;return 29;
    case 35: *bytes=4;*components=2;return 23;
    case 36: *bytes=4;*components=2;return 27;
    case 37: *bytes=4;*components=2;return 24;
    case 38: *bytes=4;*components=2;return 28;
    case 41: *bytes=4;*components=1;return 22;
    case 42: *bytes=4;*components=1;return 20;
    case 43: *bytes=4;*components=1;return 21;
    case 49: *bytes=2;*components=2;return 14;
    case 50: *bytes=2;*components=2;return 18;
    case 51: *bytes=2;*components=2;return 15;
    case 52: *bytes=2;*components=2;return 19;
    case 54: *bytes=2;*components=1;return 13;
    case 56: *bytes=2;*components=1;return 7;
    case 57: *bytes=2;*components=1;return 11;
    case 58: *bytes=2;*components=1;return 8;
    case 59: *bytes=2;*components=1;return 12;
    case 61: *bytes=1;*components=1;return 1;
    case 62: *bytes=1;*components=1;return 5;
    case 63: *bytes=1;*components=1;return 2;
    case 64: *bytes=1;*components=1;return 6;
    default: *bytes=0;*components=0;return 0;
    }
}
static int retail_linear_desc(const D3D12_RESOURCE_DESC *d){
    unsigned bytes,channels;
    if(!d||(UINT)d->Layout!=256||!d->Width||d->Width>16384||!d->Height||d->Height>16384||
       d->SampleDesc.Count!=1||d->SampleDesc.Quality||((UINT)d->Flags&~0x00300004u)||
       ((d->Flags&D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)&&d->Format==DXGI_FORMAT_R8G8B8A8_UNORM_SRGB)||
       (d->Alignment&&d->Alignment!=256&&d->Alignment!=4096&&d->Alignment!=65536)||
       !retail_typed_format(d->Format,&bytes,&channels))return 0;
    if(d->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D)
        return d->DepthOrArraySize==1&&d->MipLevels==1&&d->Width*d->Height*bytes<=65536&&
               !(d->Flags&D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
    return d->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE1D&&d->Height==1&&
        d->DepthOrArraySize&&d->DepthOrArraySize<=3&&d->MipLevels&&d->MipLevels<=3&&
        (d->Width>>(d->MipLevels-1));
}
static UINT retail_linear_srv_kind(const D3D12_RESOURCE_DESC *shape,const D3D12_SHADER_RESOURCE_VIEW_DESC *view){
    if(!view)return 0;
    UINT first,levels,kind;
    FLOAT lod;
    switch(view->ViewDimension){
    case D3D12_SRV_DIMENSION_TEXTURE1D:
        if(shape->Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE1D||shape->DepthOrArraySize!=1)return 0;
        first=view->Texture1D.MostDetailedMip;levels=view->Texture1D.MipLevels;
        lod=view->Texture1D.ResourceMinLODClamp;kind=8;break;
    case D3D12_SRV_DIMENSION_TEXTURE1DARRAY:
        if(shape->Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE1D||view->Texture1DArray.FirstArraySlice||
           view->Texture1DArray.ArraySize!=shape->DepthOrArraySize)return 0;
        first=view->Texture1DArray.MostDetailedMip;levels=view->Texture1DArray.MipLevels;
        lod=view->Texture1DArray.ResourceMinLODClamp;kind=12;break;
    case D3D12_SRV_DIMENSION_TEXTURE2DARRAY:
        if(shape->Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE2D||view->Texture2DArray.FirstArraySlice||
           view->Texture2DArray.ArraySize!=1||view->Texture2DArray.PlaneSlice)return 0;
        first=view->Texture2DArray.MostDetailedMip;levels=view->Texture2DArray.MipLevels;
        lod=view->Texture2DArray.ResourceMinLODClamp;kind=13;break;
    default:return 0;
    }
    return !first&&lod==0&&(levels==shape->MipLevels||levels==UINT32_MAX)?kind:0;
}
typedef struct { uint64_t address; } TestAddress;
static void check_record(const D3D12_RESOURCE_DESC *shape,const TestAddress *desc,UINT kind,const uint32_t expected[8]){
    unsigned texel,channels;
        UINT format=retail_typed_format(shape->Format,&texel,&channels),select=0;
        for(UINT c=0;c<4;c++)select|=(c<channels?4+c:c==3?1u:0u)<<(3*c);
        UINT w=(UINT)shape->Width-1,last=shape->MipLevels-1;
        uint32_t record[8]={(uint32_t)(desc->address>>8),(uint32_t)(desc->address>>40)|(format<<20)|((w&3)<<30),
            0x80000000u|((shape->Height-1)<<14)|(w>>2),(kind<<28)|(last<<16)|select,
            shape->DepthOrArraySize-1u,0x80400000u|(last<<4),0,0};

    assert(memcmp(record,expected,sizeof(record))==0);
}
int main(void){
    D3D12_RESOURCE_DESC shape={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE1D,.Width=256,.Height=1,.DepthOrArraySize=1,.MipLevels=1,.Format=29,.Layout=256,.Flags=0x300000,.SampleDesc={1,0}};
    D3D12_SHADER_RESOURCE_VIEW_DESC view={.Format=29,.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE1D,.Texture1D={.MipLevels=1}};
    const TestAddress source={0x123456781000ull};
    const uint32_t expected[8]={0x34567810,0xc8200012,0x8000003f,0x80000fac,0,0x80400000,0,0};
    for(UINT alignment=0;alignment<=4096;alignment+=4096){
        shape.Alignment=alignment;
        assert(retail_linear_desc(&shape));
        for(UINT sentinel=0;sentinel<2;sentinel++){
            view.Texture1D.MipLevels=sentinel?UINT32_MAX:1;
            UINT kind=retail_linear_srv_kind(&shape,&view);
            assert(kind==8);
            check_record(&shape,&source,kind,expected);
        }
    }
    view.Texture1D.ResourceMinLODClamp=1;assert(!retail_linear_srv_kind(&shape,&view));
    view.Texture1D.ResourceMinLODClamp=0;view.Texture1D.MostDetailedMip=1;assert(!retail_linear_srv_kind(&shape,&view));
    view.Texture1D.MostDetailedMip=0;view.Texture1D.MipLevels=0;assert(!retail_linear_srv_kind(&shape,&view));
    view.Texture1D.MipLevels=1;shape.DepthOrArraySize=2;assert(!retail_linear_srv_kind(&shape,&view));
    view.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE1DARRAY;view.Texture1DArray.ArraySize=2;
    assert(retail_linear_srv_kind(&shape,&view)==12);
    view.Texture1DArray.FirstArraySlice=1;assert(!retail_linear_srv_kind(&shape,&view));
    shape.DepthOrArraySize=1;shape.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D;assert(!retail_linear_srv_kind(&shape,&view));
    view.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE2DARRAY;view.Texture2DArray.FirstArraySlice=0;view.Texture2DArray.ArraySize=1;
    assert(retail_linear_srv_kind(&shape,&view)==13);
    view.Texture2DArray.PlaneSlice=1;assert(!retail_linear_srv_kind(&shape,&view));
    puts("PASS scalar 1D 32-byte records, full mip sentinels, array kinds and rejected subviews");
}
