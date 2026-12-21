#pragma once
#include <array>
#include <cstdint>
#include <cstdlib>
#include <string>
#include <vector>
// Deliberately identical wire format to marker.rs, checked by cross-language vectors.
namespace marker {
constexpr int Width=860,Height=144;
constexpr std::array<int,4> Dynamic{298,84,562,96},Static{394,100,466,112};
constexpr uint32_t Guard=0x607080,Zero=0x202020,One=0xe0e0e0,Control=0xa65c39d2;
inline uint16_t crc(const uint8_t* p,size_t n) {
    uint16_t c=0xffff;
    for(size_t i=0;i<n;++i) {c^=uint16_t(p[i])<<8;for(int b=0;b<8;++b)c=uint16_t((c<<1)^((c&0x8000)?0x1021:0));}
    return c;
}
inline std::array<uint8_t,16> packet(uint64_t nonce,uint32_t token) {
    std::array<uint8_t,16> p{};p[0]=0xd7;p[1]=0x26;
    for(int i=0;i<8;++i)p[2+i]=uint8_t(nonce>>(56-i*8));
    for(int i=0;i<4;++i)p[10+i]=uint8_t(token>>(24-i*8));
    auto sum=crc(p.data(),14);p[14]=uint8_t(sum>>8);p[15]=uint8_t(sum);return p;
}
inline std::vector<uint32_t> reference(const uint8_t* bytes,size_t count) {
    const size_t width=count*16+8;
    std::vector<uint32_t> p(width*12,0xff000000|Guard);
    for(size_t i=0;i<count*8;++i)for(int y=2;y<10;++y)for(int x=0;x<2;++x)
        p[y*width+4+i*2+x]=0xff000000|((bytes[i/8]>>(7-i%8))&1?One:Zero);
    return p;
}
inline bool closeColor(uint32_t a,uint32_t b) {
    if((a>>24)<248)return false;
    for(int shift:{0,8,16})if(std::abs(int((a>>shift)&255)-int((b>>shift)&255))>1)return false;
    return true;
}
inline std::string decode(const std::vector<uint32_t>& pixels,size_t count,std::vector<uint8_t>& bytes) {
    const size_t width=count*16+8;
    if(pixels.size()!=width*12)return "pixel_count";
    bytes.assign(count,0);
    for(size_t i=0;i<count*8;++i) {
        const auto color=pixels[2*width+4+i*2];
        if(closeColor(color,One))bytes[i/8]|=uint8_t(1u<<(7-i%8));
        else if(!closeColor(color,Zero))return "bit_color";
    }
    auto expected=reference(bytes.data(),count);
    for(size_t i=0;i<pixels.size();++i)if(!closeColor(pixels[i],expected[i]))return "guard_or_cell";
    return {};
}
inline uint64_t hash(const std::vector<uint32_t>& pixels) {
    uint64_t value=1469598103934665603ull;
    for(auto p:pixels)for(int shift:{0,8,16,24})value=(value^((p>>shift)&255))*1099511628211ull;
    return value;
}
struct Result {bool valid=false;std::string reason;uint64_t nonce=0,staticHash=0,dynamicHash=0;uint32_t token=0;};
inline Result identify(const std::vector<uint32_t>& dynamic,const std::vector<uint32_t>& fixed,uint64_t expectedNonce) {
    Result r;std::vector<uint8_t> b,s;
    r.reason=decode(dynamic,16,b);if(!r.reason.empty()){r.reason="dynamic_"+r.reason;return r;}
    if(b[0]!=0xd7||b[1]!=0x26){r.reason="magic";return r;}
    if(crc(b.data(),14)!=(uint16_t(b[14])<<8|b[15])){r.reason="crc";return r;}
    for(int i=0;i<8;++i)r.nonce=(r.nonce<<8)|b[2+i];
    for(int i=0;i<4;++i)r.token=(r.token<<8)|b[10+i];
    if(r.nonce!=expectedNonce){r.reason="nonce";return r;}
    r.reason=decode(fixed,4,s);if(!r.reason.empty()){r.reason="static_"+r.reason;return r;}
    const std::vector<uint8_t> expected{0xa6,0x5c,0x39,0xd2};
    if(s!=expected){r.reason="static_packet";return r;}
    r.valid=true;r.reason="valid_pixels";r.staticHash=hash(fixed);r.dynamicHash=hash(dynamic);return r;
}
}
