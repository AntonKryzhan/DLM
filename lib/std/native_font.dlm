module std.native_font

native {
    trust "dlm.font.v1";
    extern "C" fn dlm_font_open(bytes: Ptr<U8>, count: USize) -> OpaqueHandle from "dlm.font.v1" guarantees(NoUnwind);
    extern "C" fn dlm_font_close(face: OpaqueHandle) -> Unit from "dlm.font.v1" guarantees(NoUnwind);
    extern "C" fn dlm_font_mask(face: OpaqueHandle, codepoint: U32, height: U32, metrics: Ptr<I32>,
        pixels: Ptr<U8>, capacity: USize) -> I32 from "dlm.font.v1" guarantees(NoUnwind);

    record FontFace repr(C) { inner: Resource<OpaqueHandle,font_face_close>; }
    record FontGlyph repr(C) {
        left: I32; top: I32; width: USize; height: USize; advance64: I32; coverage: Buffer<U8>; status: I32;
    }

    unsafe fn font_face_close(face: &mut OpaqueHandle) -> Unit guarantees(NoUnwind) {
        dlm_font_close(*face);
    }

    fn font_face(bytes: Slice<U8>) -> FontFace {
        unsafe { return FontFace(resource(dlm_font_open(data(bytes),len(bytes)))); }
    }

    fn font_loaded(face: &FontFace) -> Bool {
        return *resource_get(&face.inner) != handle(null<U8>());
    }

    fn font_glyph(face: &FontFace, codepoint: U32, height: U32) -> FontGlyph {
        let mut glyph: FontGlyph = zero<FontGlyph>();
        if height == 0 || height > 256 { glyph.status = -1; return move glyph; }
        let side: USize = cast<USize>(height)*4 + 4;
        let mut metrics: Array<I32,5> = zero<Array<I32,5>>();
        let mut pixels: Buffer<U8> = buffer<U8>(side*side);
        unsafe {
            glyph.status = dlm_font_mask(*resource_get(&face.inner),codepoint,height,data(&mut metrics),data(&mut pixels),side*side);
        }
        if glyph.status == 0 {
            glyph.left = metrics[0];
            glyph.top = metrics[1];
            glyph.width = cast<USize>(metrics[2]);
            glyph.height = cast<USize>(metrics[3]);
            glyph.advance64 = metrics[4];
            let count: USize = glyph.width*glyph.height;
            glyph.coverage = buffer<U8>(count);
            for i in 0..count { glyph.coverage[i] = pixels[i]; }
        }
        return move glyph;
    }
}
