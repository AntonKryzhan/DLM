module std.dsp

native {
    // All coefficient banks use forward windows. For polyphase filtering,
    // phase p occupies [p*taps, (p+1)*taps), and position/phases is the
    // input-window offset. Keep position and overlapping history across blocks.
    fn dsp_blackman_f64(k: F64, end: F64) -> F64 {
        let w: F64 = 6.2831853071795864769 * k / end;
        return 0.42 - 0.5*cos(w) + 0.08*cos(2.0*w);
    }

    fn polyphase_design_f64(phases: USize, taps: USize, cutoff: F64) -> Buffer<F64> {
        assert(phases > 0 && taps >= 3 && is_finite(cutoff) && cutoff > 0.0 && cutoff < 0.5);
        let mut weights: Buffer<F64> = buffer<F64>(phases*taps);
        let end: F64 = F64(taps-1);
        for p in 0..phases {
            let frac: F64 = F64(p)/F64(phases);
            let start: USize = p*taps;
            let mut total: F64 = 0.0;
            for k in 0..taps {
                let x: F64 = F64(k)-0.5*end-frac;
                let mut h: F64 = 2.0*cutoff;
                if x != 0.0 { h = sin(6.2831853071795864769*cutoff*x)/(3.1415926535897932385*x); }
                h = h*dsp_blackman_f64(F64(k),end);
                weights[start+k] = h;
                total = total+h;
            }
            assert(is_finite(total) && total != 0.0);
            for k in 0..taps { weights[start+k] = weights[start+k]/total; }
        }
        return move weights;
    }

    // Odd full length 4*pairs-1; zero taps on the odd phase except the
    // center (0.5). The even phase is stored without the zero coefficients.
    fn halfband_even_taps_f64(pairs: USize) -> Buffer<F64> {
        assert(pairs >= 2);
        let count: USize = 2*pairs;
        let end: F64 = F64(pairs*4-2);
        let center: F64 = F64(count-1);
        let mut weights: Buffer<F64> = buffer<F64>(count);
        let mut total: F64 = 0.0;
        for i in 0..count {
            let k: F64 = F64(i*2);
            let x: F64 = k-center;
            let h: F64 = sin(1.5707963267948966192*x)/(3.1415926535897932385*x)*dsp_blackman_f64(k,end);
            weights[i] = h;
            total = total+h;
        }
        assert(is_finite(total) && total != 0.0);
        for i in 0..count { weights[i] = 0.5*weights[i]/total; }
        return move weights;
    }

    fn polyphase_design_f32(phases: USize, taps: USize, cutoff: F32) -> Buffer<F32> {
        let src: Buffer<F64> = polyphase_design_f64(phases,taps,F64(cutoff));
        let mut out: Buffer<F32> = buffer<F32>(len(src));
        for i in 0..len(src) { out[i] = F32(src[i]); }
        return move out;
    }

    fn halfband_even_taps_f32(pairs: USize) -> Buffer<F32> {
        let src: Buffer<F64> = halfband_even_taps_f64(pairs);
        let mut out: Buffer<F32> = buffer<F32>(len(src));
        for i in 0..len(src) { out[i] = F32(src[i]); }
        return move out;
    }

    fn fir_phase_f64(taps: &Buffer<F64>, tap_offset: USize, history: &Buffer<F64>, history_offset: USize, length: USize) -> F64 guarantees(NoAlloc,NoBlocking,NoIO,BoundedWork,ThreadSafe) {
        return dsp_fir_phase_f64(taps,tap_offset,history,history_offset,length);
    }

    record DspBiquadF64 repr(C) { b0: F64; b1: F64; b2: F64; a1: F64; a2: F64; }
    record DspBiquadF32 repr(C) { b0: F32; b1: F32; b2: F32; a1: F32; a2: F32; }

    fn dsp_biquad_design_f64(rate: F64, cutoff: F64, q: F64, highpass: Bool) -> DspBiquadF64 {
        assert(is_finite(rate) && is_finite(cutoff) && is_finite(q) && rate > 0.0 && cutoff > 0.0 && cutoff < rate*0.5 && q > 0.0);
        let omega: F64 = 6.2831853071795864769*(cutoff/rate);
        let alpha: F64 = 0.5*sin(omega)/q;
        assert(is_finite(alpha));
        let inv: F64 = 1.0/(1.0+alpha);
        let cosine: F64 = cos(omega);
        let mut h: F64 = sin(omega*0.5);
        if highpass { h = cos(omega*0.5); }
        let b: F64 = h*h*inv;
        let mut b1: F64 = 2.0*b;
        if highpass { b1 = -b1; }
        return DspBiquadF64(b,b1,b,-2.0*cosine*inv,(1.0-alpha)*inv);
    }

    fn biquad_lowpass_f64(rate: F64, cutoff: F64, q: F64) -> DspBiquadF64 {
        return dsp_biquad_design_f64(rate,cutoff,q,false);
    }

    fn biquad_highpass_f64(rate: F64, cutoff: F64, q: F64) -> DspBiquadF64 {
        return dsp_biquad_design_f64(rate,cutoff,q,true);
    }

    fn biquad_lowpass_f32(rate: F32, cutoff: F32, q: F32) -> DspBiquadF32 {
        let c: DspBiquadF64 = biquad_lowpass_f64(F64(rate),F64(cutoff),F64(q));
        return DspBiquadF32(F32(c.b0),F32(c.b1),F32(c.b2),F32(c.a1),F32(c.a2));
    }

    fn biquad_highpass_f32(rate: F32, cutoff: F32, q: F32) -> DspBiquadF32 {
        let c: DspBiquadF64 = biquad_highpass_f64(F64(rate),F64(cutoff),F64(q));
        return DspBiquadF32(F32(c.b0),F32(c.b1),F32(c.b2),F32(c.a1),F32(c.a2));
    }

    fn polyphase_f32(input: &Buffer<F32>, weights: &Buffer<F32>, output: &mut Buffer<F32>, offset: USize,
        phases: USize, taps: USize, position: USize, step: USize, count: USize, flush: Bool) -> USize guarantees(NoAlloc,NoBlocking,NoIO,BoundedWork,ThreadSafe) {
        return dsp_polyphase_block_f32(input,weights,output,offset,phases,taps,position,step,count,flush);
    }

    record DspHalfbandF32 repr(C) { even: F32; odd: F32; }

    // Caller supplies the center sample of the opposite phase. The dot
    // product reads the packed even phase; no multiplication by zero taps.
    fn halfband_decimate_f32(even_samples: &Buffer<F32>, even_taps: &Buffer<F32>, offset: USize, center_sample: F32) -> F32 guarantees(NoAlloc,NoBlocking,NoIO,BoundedWork,ThreadSafe) {
        assert(len(even_taps) > 0 && len(even_taps)%2 == 0);
        return dsp_dot_f32(even_taps,0,even_samples,offset,len(even_taps))+0.5*center_sample;
    }

    fn halfband_interpolate_f32(input: &Buffer<F32>, even_taps: &Buffer<F32>, offset: USize, center_sample: F32) -> DspHalfbandF32 guarantees(NoAlloc,NoBlocking,NoIO,BoundedWork,ThreadSafe) {
        assert(len(even_taps) > 0 && len(even_taps)%2 == 0);
        return DspHalfbandF32(2.0*dsp_dot_f32(even_taps,0,input,offset,len(even_taps)),center_sample);
    }

    fn biquad_write_f32(weights: &mut Buffer<F32>, section: USize, c: DspBiquadF32) -> Unit guarantees(NoAlloc,NoBlocking,NoIO,BoundedWork,ThreadSafe) {
        assert(section < len(weights)/5);
        let i: USize = section*5;
        weights[i] = c.b0; weights[i+1] = c.b1; weights[i+2] = c.b2; weights[i+3] = c.a1; weights[i+4] = c.a2;
    }

    fn biquad_reset_f32(state: &mut Buffer<F32>) -> Unit guarantees(NoAlloc,NoBlocking,NoIO,BoundedWork,ThreadSafe) {
        for i in 0..len(state) { state[i] = 0.0; }
    }

    // Interleaved audio [frame][channel]; each section uses five normalized
    // coefficients and 2*channels state values, grouped by z1 then z2.
    fn biquad_cascade_f32(audio: &mut Buffer<F32>, state: &mut Buffer<F32>, weights: &Buffer<F32>, frames: USize,
        channels: USize, sections: USize, flush: Bool) -> Unit guarantees(NoAlloc,NoBlocking,NoIO,BoundedWork,ThreadSafe) {
        dsp_biquad_bank_f32(audio,state,weights,frames,channels,sections,flush);
    }

    fn polyphase_f64(input: &Buffer<F64>, weights: &Buffer<F64>, output: &mut Buffer<F64>, offset: USize,
        phases: USize, taps: USize, position: USize, step: USize, count: USize, flush: Bool) -> USize guarantees(NoAlloc,NoBlocking,NoIO,BoundedWork,ThreadSafe) {
        return dsp_polyphase_block_f64(input,weights,output,offset,phases,taps,position,step,count,flush);
    }

    record DspHalfbandF64 repr(C) { even: F64; odd: F64; }

    // Caller supplies the center sample of the opposite phase. The dot
    // product reads the packed even phase; no multiplication by zero taps.
    fn halfband_decimate_f64(even_samples: &Buffer<F64>, even_taps: &Buffer<F64>, offset: USize, center_sample: F64) -> F64 guarantees(NoAlloc,NoBlocking,NoIO,BoundedWork,ThreadSafe) {
        assert(len(even_taps) > 0 && len(even_taps)%2 == 0);
        return dsp_dot_f64(even_taps,0,even_samples,offset,len(even_taps))+0.5*center_sample;
    }

    fn halfband_interpolate_f64(input: &Buffer<F64>, even_taps: &Buffer<F64>, offset: USize, center_sample: F64) -> DspHalfbandF64 guarantees(NoAlloc,NoBlocking,NoIO,BoundedWork,ThreadSafe) {
        assert(len(even_taps) > 0 && len(even_taps)%2 == 0);
        return DspHalfbandF64(2.0*dsp_dot_f64(even_taps,0,input,offset,len(even_taps)),center_sample);
    }

    fn biquad_write_f64(weights: &mut Buffer<F64>, section: USize, c: DspBiquadF64) -> Unit guarantees(NoAlloc,NoBlocking,NoIO,BoundedWork,ThreadSafe) {
        assert(section < len(weights)/5);
        let i: USize = section*5;
        weights[i] = c.b0; weights[i+1] = c.b1; weights[i+2] = c.b2; weights[i+3] = c.a1; weights[i+4] = c.a2;
    }

    fn biquad_reset_f64(state: &mut Buffer<F64>) -> Unit guarantees(NoAlloc,NoBlocking,NoIO,BoundedWork,ThreadSafe) {
        for i in 0..len(state) { state[i] = 0.0; }
    }

    // Interleaved audio [frame][channel]; each section uses five normalized
    // coefficients and 2*channels state values, grouped by z1 then z2.
    fn biquad_cascade_f64(audio: &mut Buffer<F64>, state: &mut Buffer<F64>, weights: &Buffer<F64>, frames: USize,
        channels: USize, sections: USize, flush: Bool) -> Unit guarantees(NoAlloc,NoBlocking,NoIO,BoundedWork,ThreadSafe) {
        dsp_biquad_bank_f64(audio,state,weights,frames,channels,sections,flush);
    }

}
