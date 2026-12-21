#include "marker.hpp"
#include <iostream>
#include <stdexcept>
int main() {
    unsigned passed = 0;
    auto check = [&](bool ok) { if (!ok) throw std::runtime_error("marker_contract_failure"); ++passed; };
    constexpr uint64_t nonce=0xa32f509d81c761e4ull;
    check(marker::crc(reinterpret_cast<const uint8_t*>("123456789"),9)==0xcbf43926u);
    for (uint32_t token : {0u,1u,0xffffffffu,0x12345678u,marker::StaticToken}) {
        auto r=marker::decode(marker::render(nonce,token),nonce);
        check(r.accepted && r.token==token);
    }
    auto p=marker::render(nonce,9); auto a=marker::decode(p,nonce);
    auto b=marker::decode(marker::render(nonce,10),nonce);
    check(a.accepted && b.accepted && a.staticHash==b.staticHash && a.frameHash!=b.frameHash);
    check(marker::decode(p,nonce+1).reason=="dynamic_nonce");
    check(marker::decode(marker::render(nonce,9,1),nonce).reason=="dynamic_nonce");
    check(marker::decode(marker::render(nonce,9,2),nonce).reason=="dynamic_crc");
    check(marker::decode(marker::render(nonce,9,4),nonce).reason=="static_packet");
    p[112*marker::Width+16]^=0x00ffffff;
    check(marker::decode(p,nonce).reason=="changing_region");
    p=marker::render(nonce,9); p[16*marker::Width+16]^=0x000000ff;
    check(marker::decode(p,nonce).reason=="dynamic_pixels");
    p=marker::render(nonce,9); p[16*marker::Width+16]&=0x00ffffff;
    check(marker::decode(p,nonce).reason=="dynamic_pixels");
    check(marker::decode(nullptr,0,0,512,160,nonce).reason=="buffer_bounds");
    check(marker::decode(nullptr,0,0,511,160,nonce).reason=="dimensions");
    auto data=reinterpret_cast<const uint8_t*>(p.data());
    check(marker::decode(data,p.size()*4,2047,512,160,nonce).reason=="buffer_bounds");
    check(marker::decode(data,p.size()*4-1,2048,512,160,nonce).reason=="buffer_bounds");
    std::vector<uint8_t> padded(2112*160);
    p=marker::render(nonce,9);
    for(unsigned y=0;y<160;++y) std::memcpy(padded.data()+2112*y,p.data()+512*y,2048);
    check(marker::decode(padded.data(),padded.size(),2112,512,160,nonce).accepted);
    check(marker::decode(padded.data(),padded.size(),16385,512,160,nonce).reason=="buffer_bounds");
    std::cout << "{\"status\":\"PASS\",\"tests\":" << passed << "}\n";
}
