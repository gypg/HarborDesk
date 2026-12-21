#pragma once
#include <array>
#include <cstdint>
#include <cstring>
#include <string>
#include <vector>

namespace marker {
constexpr unsigned Width = 512, Height = 160, Bits = 160, Cell = 3;
constexpr uint32_t StaticToken = uint32_t('S') | uint32_t('T')<<8 | uint32_t('A')<<16 | uint32_t('T')<<24;
using Packet = std::array<uint8_t, 20>;
inline uint32_t crc(const uint8_t* p, size_t count) {
    uint32_t value = ~0u;
    for (size_t n = 0; n < count; ++n) {
        value ^= p[n];
        for (unsigned b = 0; b < 8; ++b) value = (value >> 1) ^ (0xedb88320u & (0u - (value & 1)));
    }
    return ~value;
}
inline Packet packet(uint64_t nonce, uint32_t token) {
    Packet p{};
    p[0] = 'O'; p[1] = 'W'; p[2] = 'C'; p[3] = '1';
    for (unsigned n = 0; n < 8; ++n) p[4+n] = uint8_t(nonce >> (8*n));
    for (unsigned n = 0; n < 4; ++n) p[12+n] = uint8_t(token >> (8*n));
    auto sum = crc(p.data(), 16);
    for (unsigned n = 0; n < 4; ++n) p[16+n] = uint8_t(sum >> (8*n));
    return p;
}
inline void rectangle(std::vector<uint32_t>& pixels, unsigned x, unsigned y,
                      unsigned width, unsigned height, unsigned gray) {
    const uint32_t color = 0xff000000u | gray * 0x010101;
    for (unsigned yy = y; yy < y+height; ++yy)
        for (unsigned xx = x; xx < x+width; ++xx) pixels[yy*Width+xx] = color;
}
inline void strip(std::vector<uint32_t>& p, unsigned y, const Packet& bytes, bool invert) {
    for (unsigned bit = 0; bit < Bits; ++bit) {
        bool value = ((bytes[bit/8] >> (bit%8)) & 1) != 0;
        rectangle(p, 16+bit*Cell, y, Cell, 8, (value != invert) ? 224 : 32);
    }
}
inline std::vector<uint32_t> render(uint64_t nonce, uint32_t token, unsigned fault = 0) {
    std::vector<uint32_t> p(Width*Height, 0xff303030u);
    auto dynamic = packet(nonce ^ ((fault & 1) ? 1 : 0), token);
    if (fault & 2) dynamic[16] ^= 1;
    strip(p, 16, dynamic, false); strip(p, 32, dynamic, true);
    auto fixed = packet(nonce, StaticToken ^ ((fault & 4) ? 1 : 0));
    strip(p, 64, fixed, false); strip(p, 80, fixed, true);
    for (unsigned bit = 0; bit < 32; ++bit)
        rectangle(p, 16+bit*12, 112, 12, 24, ((token >> bit) & 1) ? 224 : 32);
    return p;
}
struct Result {
    bool accepted = false;
    std::string reason;
    uint32_t token = 0;
    bool tokenDecoded = false;
    uint64_t frameHash = 1469598103934665603ull, staticHash = 1469598103934665603ull;
};
inline bool pixel(const uint8_t* p, bool bit) {
    const int expected = bit ? 224 : 32;
    for (unsigned c = 0; c < 3; ++c) if (int(p[c]) < expected-6 || int(p[c]) > expected+6) return false;
    return p[3] >= 248;
}
inline bool readStrip(const uint8_t* p, size_t stride, unsigned y, bool invert, Packet& out) {
    for (unsigned bit = 0; bit < Bits; ++bit) {
        const auto center = p + (y+4)*stride + (16+bit*Cell+1)*4;
        const bool bright = center[0] > 127;
        for (unsigned yy = y; yy < y+8; ++yy)
            for (unsigned xx = 16+bit*Cell; xx < 16+(bit+1)*Cell; ++xx)
                if (!pixel(p+yy*stride+xx*4, bright)) return false;
        if (bright != invert) out[bit/8] |= uint8_t(1u << (bit%8));
    }
    return true;
}
inline uint32_t word(const Packet& p, unsigned offset) {
    uint32_t value = 0;
    for (unsigned n = 0; n < 4; ++n) value |= uint32_t(p[offset+n]) << (8*n);
    return value;
}
inline std::string validate(const Packet& p, uint64_t nonce) {
    if (p[0]!='O' || p[1]!='W' || p[2]!='C' || p[3]!='1') return "magic";
    if (word(p,16) != crc(p.data(),16)) return "crc";
    uint64_t actual = 0;
    for (unsigned n = 0; n < 8; ++n) actual |= uint64_t(p[4+n]) << (8*n);
    if (actual != nonce) return "nonce";
    return {};
}
inline Result decode(const uint8_t* p, size_t bytes, size_t stride,
                     unsigned width, unsigned height, uint64_t nonce) {
    Result r;
    auto reject = [&](const char* why) { r.reason = why; return r; };
    if (width != Width || height != Height) return reject("dimensions");
    if (!p || stride < Width*4 || stride > 16384 || bytes < stride*Height) return reject("buffer_bounds");
    Packet a{}, b{}, s{}, t{};
    if (!readStrip(p,stride,16,false,a) || !readStrip(p,stride,32,true,b)) return reject("dynamic_pixels");
    if (a != b) return reject("dynamic_duplicate");
    r.token = word(a,12); r.tokenDecoded = true;
    auto why = validate(a,nonce);
    if (!why.empty()) { r.reason = "dynamic_"+why; return r; }
    if (!readStrip(p,stride,64,false,s) || !readStrip(p,stride,80,true,t)) return reject("static_pixels");
    if (s != t || !validate(s,nonce).empty() || word(s,12) != StaticToken) return reject("static_packet");
    for (unsigned bit = 0; bit < 32; ++bit)
        for (unsigned y = 112; y < 136; ++y)
            for (unsigned x = 16+bit*12; x < 16+(bit+1)*12; ++x)
                if (!pixel(p+y*stride+x*4, ((r.token >> bit)&1)!=0)) return reject("changing_region");
    for (unsigned y = 0; y < Height; ++y)
        for (unsigned x = 0; x < Width*4; ++x) {
            auto value = p[y*stride+x];
            r.frameHash = (r.frameHash ^ value)*1099511628211ull;
            if ((y>=64 && y<72) || (y>=80 && y<88)) r.staticHash=(r.staticHash ^ value)*1099511628211ull;
        }
    r.accepted = true; r.reason = "accepted"; return r;
}
inline Result decode(const std::vector<uint32_t>& p, uint64_t nonce) {
    return decode(reinterpret_cast<const uint8_t*>(p.data()),p.size()*4,Width*4,Width,Height,nonce);
}
}
