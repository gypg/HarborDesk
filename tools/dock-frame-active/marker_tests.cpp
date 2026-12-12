#include "marker.hpp"
#include <iostream>
#include <stdexcept>
int main() {
    int count=0;auto test=[&](bool b){if(!b)throw std::runtime_error("marker_test_failure");++count;};
    const uint8_t text[]{'1','2','3','4','5','6','7','8','9'};test(marker::crc(text,9)==0x29b1);
    const uint8_t control[]{0xa6,0x5c,0x39,0xd2};auto s=marker::reference(control,4);
    constexpr uint64_t nonce=0xa32f509d81c761e4ull;
    for(auto token:{0u,1u,0xffffffffu,0x70000001u}) {
        auto b=marker::packet(nonce,token);auto p=marker::reference(b.data(),b.size());
        auto r=marker::identify(p,s,nonce);test(r.valid&&r.token==token&&r.nonce==nonce);
        test(marker::identify(p,s,nonce^1).reason=="nonce");
        b[13]^=1;test(marker::identify(marker::reference(b.data(),b.size()),s,nonce).reason=="crc");
    }
    auto b=marker::packet(nonce,19);auto p=marker::reference(b.data(),16);
    p[0]^=0x20;test(marker::identify(p,s,nonce).reason=="dynamic_guard_or_cell");
    p=marker::reference(b.data(),16);p[0]&=0xffffff;test(marker::identify(p,s,nonce).reason=="dynamic_guard_or_cell");
    const uint8_t wrong[]{0xa6,0x5c,0x39,0xd3};test(marker::identify(p,marker::reference(wrong,4),nonce).valid==false);
    p=marker::reference(b.data(),16);test(marker::identify(p,marker::reference(wrong,4),nonce).reason=="static_packet");
    p.pop_back();test(marker::identify(p,s,nonce).reason=="dynamic_pixel_count");
    p=marker::reference(b.data(),16);
    auto shifted=p;
    for(size_t y=0;y<12;++y)for(size_t x=0;x<264;++x)shifted[y*264+x]=x?p[y*264+x-1]:0xff303030;
    test(!marker::identify(shifted,s,nonce).valid);
    shifted=p;shifted[4*264+50]=0xff303030;test(!marker::identify(shifted,s,nonce).valid);
    auto inverse=b;inverse[2]^=0xff;test(marker::identify(marker::reference(inverse.data(),16),s,nonce).reason=="crc");
    inverse=b;inverse[0]=0;test(marker::identify(marker::reference(inverse.data(),16),s,nonce).reason=="magic");
    auto shortStatic=s;shortStatic.pop_back();test(marker::identify(p,shortStatic,nonce).reason=="static_pixel_count");
    auto dirtyStatic=s;dirtyStatic[20]^=0x404040;test(!marker::identify(p,dirtyStatic,nonce).valid);
    std::cout<<"{\"status\":\"PASS\",\"tests\":"<<count<<",\"cross_language_packet\":\"d726a32f509d81c761e400000013";
    auto sum=marker::crc(b.data(),14);const char* h="0123456789abcdef";
    std::cout<<h[(sum>>12)&15]<<h[(sum>>8)&15]<<h[(sum>>4)&15]<<h[sum&15]<<"\"}\n";
}
