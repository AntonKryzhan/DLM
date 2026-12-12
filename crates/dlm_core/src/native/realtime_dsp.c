/* Packed symmetric FIR phase: length is the full phase length, not tap count. */
static double dn_fir_phase_scalar(const double *a,const double *b,size_t length){
    size_t half=length/2;double s[4]={0};
    for(size_t i=0;i<half;i++)s[i&3]+=a[i]*(b[length-1-i]+b[i]);
    double sum=((s[0]+s[1])+s[2])+s[3];
    if(length&1){double center=a[half]*b[half];return half?sum+center:center;}
    return sum;
}
#if DN_X86 && (defined(__GNUC__) || defined(__clang__))
__attribute__((target("sse2"))) static double dn_fir_phase_sse(const double *a,const double *b,size_t length){
    size_t half=length/2,i=0;__m128d s0=_mm_setzero_pd(),s1=_mm_setzero_pd();
    for(;half-i>=4;i+=4){
        __m128d r0=_mm_loadu_pd(b+length-i-2),r1=_mm_loadu_pd(b+length-i-4);
        __m128d x0=_mm_add_pd(_mm_shuffle_pd(r0,r0,1),_mm_loadu_pd(b+i));
        __m128d x1=_mm_add_pd(_mm_shuffle_pd(r1,r1,1),_mm_loadu_pd(b+i+2));
        s0=_mm_add_pd(s0,_mm_mul_pd(_mm_loadu_pd(a+i),x0));
        s1=_mm_add_pd(s1,_mm_mul_pd(_mm_loadu_pd(a+i+2),x1));
    }
    double s[4];_mm_storeu_pd(s,s0);_mm_storeu_pd(s+2,s1);
    for(;i<half;i++)s[i&3]+=a[i]*(b[length-1-i]+b[i]);
    double sum=((s[0]+s[1])+s[2])+s[3];return length&1?sum+a[half]*b[half]:sum;
}
__attribute__((target("avx2"))) static double dn_fir_phase_avx(const double *a,const double *b,size_t length){
    size_t half=length/2,i=0;__m256d s=_mm256_setzero_pd();
    for(;half-i>=4;i+=4){
        __m256d r=_mm256_permute4x64_pd(_mm256_loadu_pd(b+length-i-4),0x1b);
        __m256d x=_mm256_add_pd(r,_mm256_loadu_pd(b+i));
        s=_mm256_add_pd(s,_mm256_mul_pd(_mm256_loadu_pd(a+i),x));
    }
    double v[4];_mm256_storeu_pd(v,s);
    for(;i<half;i++)v[i&3]+=a[i]*(b[length-1-i]+b[i]);
    double sum=((v[0]+v[1])+v[2])+v[3];return length&1?sum+a[half]*b[half]:sum;
}
__attribute__((target("avx512f"))) static double dn_fir_phase_avx512(const double *a,const double *b,size_t length){
    size_t half=length/2,i=0;__m256d s=_mm256_setzero_pd();
    for(;half-i>=8;i+=8){
        __m512d r=_mm512_permutexvar_pd(_mm512_set_epi64(0,1,2,3,4,5,6,7),_mm512_loadu_pd(b+length-i-8));
        __m512d x=_mm512_mul_pd(_mm512_loadu_pd(a+i),_mm512_add_pd(r,_mm512_loadu_pd(b+i)));
        s=_mm256_add_pd(s,_mm512_castpd512_pd256(x));s=_mm256_add_pd(s,_mm512_extractf64x4_pd(x,1));
    }
    double v[4];_mm256_storeu_pd(v,s);
    for(;i<half;i++)v[i&3]+=a[i]*(b[length-1-i]+b[i]);
    double sum=((v[0]+v[1])+v[2])+v[3];return length&1?sum+a[half]*b[half]:sum;
}
#endif
static double dn_dsp_fir_phase_f64(const double *a,size_t al,size_t ao,const double *b,size_t bl,size_t bo,size_t length){
    dn_range(ao,length/2+length%2,al);dn_range(bo,length,bl);
    if(!length)return 0.0;
    a+=ao;b+=bo;
#if DN_X86 && (defined(__GNUC__) || defined(__clang__))
    int p=dn_cpu_profile();
    if(length>=16&&p==4)return dn_fir_phase_avx512(a,b,length);
    if(length>=8&&p>=3&&__builtin_cpu_supports("avx2"))return dn_fir_phase_avx(a,b,length);
    if(length>=8&&p>=2)return dn_fir_phase_sse(a,b,length);
#endif
    return dn_fir_phase_scalar(a,b,length);
}
