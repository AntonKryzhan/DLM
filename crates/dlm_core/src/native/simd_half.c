/* Conversion only. The packed storage type is Simd<U16,N>. */
static inline uint16_t dn_pack_half(float v){
    uint32_t b=dn_f32_bits(v), m=b&0x7fffff;
    unsigned s=(b>>16)&0x8000, e=(b>>23)&255;
    if(e==255 && m)return s|0x7e00|(m>>13);
    if(e>142)return s|0x7c00;
    if(e<102)return s;
    unsigned shift=13;
    if(e<113){m|=0x800000;shift=126-e;}
    else m|=(e-112)<<23;
    unsigned hi=m>>shift, half=1u<<(shift-1);
    return s|((m+half-1+(hi&1))>>shift);
}
static inline float dn_unpack_half(uint16_t h){
    unsigned s=(unsigned)(h&0x8000)<<16,e=(h>>10)&31,m=h&1023;
    if(e==0)return dn_f32_from_bits(s|dn_f32_bits(m*0x1p-24f));
    if(e==31)return dn_f32_from_bits(s|0x7f800000|(m<<13)|(m?0x400000:0));
    return dn_f32_from_bits(s|((e+112)<<23)|(m<<13));
}
static inline uint16_t dn_pack_bfloat(float v){
    uint32_t b=dn_f32_bits(v);
    if((b&0x7fffffff)>0x7f800000)return (b>>16)|64;
    return (b+0x7fff+((b>>16)&1))>>16;
}
#if DN_X86
__attribute__((target("avx,f16c")))
static void dn_f16c_store(uint16_t *dst,const float *src,size_t n){
    for(size_t i=0;i<n;i+=8){
        __m128i x=_mm256_cvtps_ph(_mm256_loadu_ps(src+i),_MM_FROUND_TO_NEAREST_INT);
        memcpy(dst+i,&x,16);
    }
}
__attribute__((target("avx,f16c")))
static void dn_f16c_load(float *dst,const uint16_t *src,size_t n){
    for(size_t i=0;i<n;i+=8){
        __m128i x;
        memcpy(&x,src+i,16);
        _mm256_storeu_ps(dst+i,_mm256_cvtph_ps(x));
    }
}
#endif

