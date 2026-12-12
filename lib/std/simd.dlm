module std.simd

native {
    fn simd_find_byte(data: &Buffer<U8>, value: U8) -> USize guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        let n: USize = len(data);
        let needle: Simd<U8,64> = simd_splat(value);
        let blocks: USize = n / 64;
        for b in 0..blocks {
            let at: USize = b * 64;
            let x: Simd<U8,64> = simd_load(data, at);
            let hit: Mask<64> = x == needle;
            if mask_any(hit) { return at + mask_first_true(hit); }
        }
        let end: USize = blocks * 64;
        if end < n {
            let live: Mask<64> = mask_from_count(n - end);
            let x: Simd<U8,64> = simd_masked_load(data, end, live);
            let hit: Mask<64> = (x == needle) & live;
            if mask_any(hit) { return end + mask_first_true(hit); }
        }
        return n;
    }

    fn simd_count_byte(data: &Buffer<U8>, value: U8) -> USize guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        let n: USize = len(data);
        let needle: Simd<U8,64> = simd_splat(value);
        let mut count: USize = 0;
        for b in 0..(n / 64) {
            let x: Simd<U8,64> = simd_load(data, b * 64);
            count = count + mask_count(x == needle);
        }
        for i in (n - n % 64)..n {
            if data[i] == value { count = count + 1; }
        }
        return count;
    }

    fn simd_filter_ge_u32(data: &Buffer<U32>, threshold: U32, out: &mut Buffer<U32>) -> USize guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        let n: USize = len(data);
        assert(len(out) >= n);
        let limit: Simd<U32,16> = simd_splat(threshold);
        let mut count: USize = 0;
        for b in 0..(n / 16) {
            let x: Simd<U32,16> = simd_load(data, b * 16);
            let keep: Mask<16> = x >= limit;
            let k: USize = mask_count(keep);
            simd_masked_store(out, count, mask_from_count<Mask<16>>(k), simd_compress(keep, x));
            count = count + k;
        }
        for i in (n - n % 16)..n {
            if data[i] >= threshold {
                out[count] = data[i];
                count = count + 1;
            }
        }
        return count;
    }

    fn simd_mix_f32(out: &mut Buffer<F32>, src: &Buffer<F32>, gain: F32) -> Unit guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        let n: USize = len(src);
        assert(len(out) >= n);
        let scale: Simd<F32,16> = simd_splat(gain);
        for b in 0..(n / 16) {
            let at: USize = b * 16;
            let x: Simd<F32,16> = simd_load(src, at);
            let y: Simd<F32,16> = simd_load(out, at);
            simd_store(out, at, simd_fma(x, scale, y));
        }
        for i in (n - n % 16)..n { out[i] = dsp_fma(src[i], gain, out[i]); }
    }

    fn simd_mix_pcm16(out: &mut Buffer<I16>, src: &Buffer<I16>) -> Unit guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        let n: USize = len(src);
        assert(len(out) >= n);
        for b in 0..(n / 32) {
            let at: USize = b * 32;
            let x: Simd<I16,32> = simd_load(src, at);
            let y: Simd<I16,32> = simd_load(out, at);
            simd_store(out, at, simd_saturating_add(x, y));
        }
        for i in (n - n % 32)..n { out[i] = saturating_add(out[i], src[i]); }
    }

    fn simd_average_u8(a: &Buffer<U8>, b: &Buffer<U8>, out: &mut Buffer<U8>) -> Unit guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        let n: USize = len(a);
        assert(len(b) == n && len(out) >= n);
        for k in 0..(n / 64) {
            let at: USize = k * 64;
            let x: Simd<U8,64> = simd_load(a, at);
            let y: Simd<U8,64> = simd_load(b, at);
            simd_store(out, at, simd_average_rounded(x, y));
        }
        for i in (n - n % 64)..n { out[i] = U8((U16(a[i]) + U16(b[i]) + 1) / 2); }
    }

    fn simd_dot_i16_i64(a: &Buffer<I16>, b: &Buffer<I16>) -> I64 guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        let n: USize = len(a);
        assert(len(b) == n);
        let mut total: I64 = 0;
        for k in 0..(n / 32) {
            let x: Simd<I16,32> = simd_load(a, k * 32);
            let y: Simd<I16,32> = simd_load(b, k * 32);
            let pair: Simd<I32,16> = simd_madd_i16(x, y);
            // The one overflowing signed pair represents +2^31.
            let overflow: Mask<16> = pair == simd_splat(-2147483648);
            let wide: Simd<I64,16> = simd_convert(pair);
            let fixed: Simd<I64,16> = simd_select(overflow, simd_splat<Simd<I64,16>>(2147483648), wide);
            total = total + simd_reduce_add(fixed);
        }
        for i in (n - n % 32)..n { total = total + I64(a[i]) * I64(b[i]); }
        return total;
    }

    fn simd_dot_u8_i8_i64(a: &Buffer<U8>, b: &Buffer<I8>) -> I64 guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        let n: USize = len(a);
        assert(len(b) == n);
        let mut total: I64 = 0;
        for k in 0..(n / 64) {
            let x: Simd<U8,64> = simd_load(a, k * 64);
            let y: Simd<I8,64> = simd_load(b, k * 64);
            let terms: Simd<I32,16> = simd_dot_u8_i8(simd_zero<Simd<I32,16>>(), x, y);
            total = total + I64(simd_reduce_add(terms));
        }
        for i in (n - n % 64)..n { total = total + I64(a[i]) * I64(b[i]); }
        return total;
    }
}
