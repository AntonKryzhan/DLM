module std.batch

native {
    fn batch_match_flags(i: USize, flags: &Buffer<U32>, required: U32, excluded: U32) -> U32 guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        let bits_: U32 = flags[i];
        if (bits_ & required) == required && (bits_ & excluded) == 0 { return 1; }
        return 0;
    }

    record BatchSpan repr(C) { start: USize; count: USize; generation: U64; }
    record BatchFrame repr(C) {
        masks: Buffer<U32>; offsets: Buffer<U32>; ids: Buffer<U32>;
        used: USize; generation: U64;
    }

    fn batch_blocks(n: USize) -> USize guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        if n == 0 { return 0; }
        return 1 + (n - 1) / 8;
    }

    fn batch_frame(capacity_: USize) -> BatchFrame {
        assert(capacity_ <= 4294967295);
        let blocks: USize = batch_blocks(capacity_);
        return BatchFrame(buffer_aligned<U32>(blocks,64),buffer_aligned<U32>(blocks,64),
            buffer_aligned<U32>(capacity_,64),0,1);
    }

    fn batch_frame_reserve(frame: &mut BatchFrame, capacity_: USize) -> Unit {
        assert(capacity_ <= 4294967295);
        let blocks: USize = batch_blocks(capacity_);
        if blocks > len(&frame.masks) { resize(&mut frame.masks,blocks); }
        if blocks > len(&frame.offsets) { resize(&mut frame.offsets,blocks); }
        if capacity_ > len(&frame.ids) { resize(&mut frame.ids,capacity_); }
    }

    fn batch_frame_reset(frame: &mut BatchFrame) -> Unit guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        frame.generation = frame.generation + 1;
        frame.used = 0;
    }

    fn batch_span_valid(frame: &BatchFrame, span: BatchSpan) -> Bool guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        return span.generation == frame.generation && span.start <= frame.used && span.count <= frame.used - span.start;
    }

    fn batch_ids(frame: &BatchFrame, span: BatchSpan) -> Slice<U32> borrows(frame) guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        assert(batch_span_valid(frame,span));
        return slice(&frame.ids,span.start,span.count);
    }

    // The inclusive sum checks each U32 addition. Once the total fits, every offset fits.
    fn batch_exclusive_sum_u32(counts: &mut Buffer<U32>, n: USize, initial: U32) -> U32 guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        assert(n <= len(counts));
        let mut carry: U32 = initial;
        for block in 0..(n / 8) {
            let at: USize = block * 8;
            let x: Simd<U32,8> = simd_load(counts,at);
            let sums: Simd<U32,8> = simd_prefix_sum(x);
            let base: Simd<U32,8> = simd_splat(carry);
            carry = carry + simd_extract_lane(sums,7);
            simd_store(counts,at,simd_wrapping_add(base,simd_wrapping_sub(sums,x)));
        }
        for i in (n - n % 8)..n {
            let x: U32 = counts[i];
            counts[i] = carry;
            carry = carry + x;
        }
        return carry;
    }

    record BatchAabb repr(C) { x0: F32; y0: F32; z0: F32; x1: F32; y1: F32; z1: F32; }
    record BatchPlane repr(C) { x: F32; y: F32; z: F32; distance: F32; }
    record BatchFrustum repr(C) { planes: Array<BatchPlane,6>; }
    record BatchBounds8 repr(C,align=64) {
        x0: Array<F32,8>; y0: Array<F32,8>; z0: Array<F32,8>;
        x1: Array<F32,8>; y1: Array<F32,8>; z1: Array<F32,8>;
        ids: Array<U32,8>; live: U32;
    }
    record BatchBounds repr(C) {
        blocks: Buffer<BatchBounds8>; slots: Buffer<U32>; used: USize; live: USize;
    }

    fn batch_bounds(id_count: USize, reserve: USize) -> BatchBounds {
        assert(id_count <= 4294967295 && reserve <= id_count);
        let mut blocks: Buffer<BatchBounds8> = buffer<BatchBounds8>(0);
        buffer_reserve(&mut blocks,batch_blocks(reserve));
        return BatchBounds(move blocks,buffer<U32>(id_count),0,0);
    }

    fn batch_valid_aabb(a: BatchAabb) -> Bool guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        return a.x0 <= a.x1 && a.y0 <= a.y1 && a.z0 <= a.z1 &&
            is_finite(a.x0) && is_finite(a.y0) && is_finite(a.z0) &&
            is_finite(a.x1) && is_finite(a.y1) && is_finite(a.z1);
    }

    fn batch_write_bounds(b: &mut BatchBounds8, k: USize, id: U32, a: BatchAabb) -> Unit guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        b.x0[k] = a.x0;
        b.y0[k] = a.y0;
        b.z0[k] = a.z0;
        b.x1[k] = a.x1;
        b.y1[k] = a.y1;
        b.z1[k] = a.z1;
        b.ids[k] = id;
        b.live = b.live | (U32(1) << U32(k));
    }

    fn batch_bounds_remove(set: &mut BatchBounds, id: U32) -> Bool guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        let key: USize = USize(id);
        if key >= len(&set.slots) || set.slots[key] == 0 { return false; }
        let slot: USize = USize(set.slots[key]) - 1;
        let block: USize = slot / 8;
        set.blocks[block].live = set.blocks[block].live ^ (U32(1) << U32(slot % 8));
        set.slots[key] = 0;
        set.live = set.live - 1;
        return true;
    }

    // Move survivors towards the front in traversal order. Keep reserved blocks for reuse.
    fn batch_bounds_pack(set: &mut BatchBounds) -> Unit guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        if set.used == set.live { return; }
        let mut next: USize = 0;
        for i in 0..set.used {
            let block: USize = i / 8;
            let k: USize = i % 8;
            if (set.blocks[block].live & (U32(1) << U32(k))) != 0 {
                if next != i {
                    let id: U32 = set.blocks[block].ids[k];
                    let a: BatchAabb = BatchAabb(set.blocks[block].x0[k],set.blocks[block].y0[k],set.blocks[block].z0[k],
                        set.blocks[block].x1[k],set.blocks[block].y1[k],set.blocks[block].z1[k]);
                    batch_write_bounds(&mut set.blocks[next / 8],next % 8,id,a);
                    set.slots[USize(id)] = U32(next + 1);
                }
                next = next + 1;
            }
        }
        for k in (next / 8)..batch_blocks(set.used) {
            set.blocks[k].live = 0;
        }
        if next % 8 != 0 { set.blocks[next / 8].live = (U32(1) << U32(next % 8)) - 1; }
        set.used = next;
    }

    fn batch_bounds_put(set: &mut BatchBounds, id: U32, a: BatchAabb) -> Bool {
        let key: USize = USize(id);
        if key >= len(&set.slots) || !batch_valid_aabb(a) { return false; }
        let entry: USize = USize(set.slots[key]);
        if entry != 0 {
            batch_write_bounds(&mut set.blocks[(entry - 1) / 8],(entry - 1) % 8,id,a);
            return true;
        }
        if set.used == len(&set.slots) || (set.used / 8 == len(&set.blocks) && set.used > set.live) {
            batch_bounds_pack(set);
        }
        let at: USize = set.used;
        if at / 8 == len(&set.blocks) { push(&mut set.blocks,zero<BatchBounds8>()); }
        batch_write_bounds(&mut set.blocks[at / 8],at % 8,id,a);
        set.slots[key] = U32(at + 1);
        set.used = at + 1;
        set.live = set.live + 1;
        return true;
    }

    fn batch_overlap_mask(i: USize, blocks: &Buffer<BatchBounds8>, q: BatchAabb) -> U32 guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        if blocks[i].live == 0 { return 0; }
        let x0: Simd<F32,8> = simd_load(&blocks[i].x0,0);
        let x1: Simd<F32,8> = simd_load(&blocks[i].x1,0);
        let y0: Simd<F32,8> = simd_load(&blocks[i].y0,0);
        let y1: Simd<F32,8> = simd_load(&blocks[i].y1,0);
        let z0: Simd<F32,8> = simd_load(&blocks[i].z0,0);
        let z1: Simd<F32,8> = simd_load(&blocks[i].z1,0);
        let x: Mask<8> = (x0 <= simd_splat(q.x1)) & (x1 >= simd_splat(q.x0));
        let y: Mask<8> = (y0 <= simd_splat(q.y1)) & (y1 >= simd_splat(q.y0));
        let z: Mask<8> = (z0 <= simd_splat(q.z1)) & (z1 >= simd_splat(q.z0));
        return blocks[i].live & U32(mask_to_bits(x & y & z));
    }

    fn batch_emit_ids(set: &BatchBounds, frame: &mut BatchFrame) -> BatchSpan guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        let n: USize = batch_blocks(set.used);
        assert(n <= len(&frame.masks) && n <= len(&frame.offsets));
        for i in 0..(n / 8) {
            let at: USize = i * 8;
            let masks: Simd<U32,8> = simd_load(&frame.masks,at);
            simd_store(&mut frame.offsets,at,simd_popcount(masks));
        }
        for i in (n - n % 8)..n {
            let mask: Mask<8> = mask_from_bits(U64(frame.masks[i]));
            frame.offsets[i] = U32(mask_count(mask));
        }
        let first: USize = frame.used;
        let end: USize = USize(batch_exclusive_sum_u32(&mut frame.offsets,n,U32(first)));
        assert(end <= len(&frame.ids));
        for i in 0..n {
            let bits_: U32 = frame.masks[i];
            if bits_ != 0 {
                let ids: Simd<U32,8> = simd_load(&set.blocks[i].ids,0);
                let at: USize = USize(frame.offsets[i]);
                if bits_ == 255 {
                    simd_store(&mut frame.ids,at,ids);
                } else {
                    let keep: Mask<8> = mask_from_bits(U64(bits_));
                    let active: Mask<8> = mask_from_count(mask_count(keep));
                    simd_masked_store(&mut frame.ids,at,active,simd_compress(keep,ids));
                }
            }
        }
        frame.used = end;
        return BatchSpan(first,end - first,frame.generation);
    }

    fn batch_overlap(set: &BatchBounds, q: BatchAabb, frame: &mut BatchFrame) -> BatchSpan guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        let n: USize = batch_blocks(set.used);
        assert(batch_valid_aabb(q) && n <= len(&frame.masks));
        for i in 0..n { frame.masks[i] = batch_overlap_mask(i,&set.blocks,q); }
        return batch_emit_ids(set,frame);
    }

    fn batch_overlap_parallel(pool: &Executor, set: &BatchBounds, q: BatchAabb, frame: &mut BatchFrame, grain: USize) -> BatchSpan {
        let n: USize = batch_blocks(set.used);
        assert(batch_valid_aabb(q) && n <= len(&frame.masks));
        parallel_map_into(pool,0,n,grain,batch_overlap_mask,&mut frame.masks,&set.blocks,q);
        return batch_emit_ids(set,frame);
    }

    fn batch_frustum_mask(i: USize, blocks: &Buffer<BatchBounds8>, view: &BatchFrustum) -> U32 guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        let mut keep: Mask<8> = mask_from_bits(U64(blocks[i].live));
        let zeroes: Simd<F32,8> = simd_zero();
        for j in 0..6 {
            if mask_none_true(keep) { return 0; }
            let p: BatchPlane = view.planes[j];
            let mut x: Simd<F32,8> = simd_load(&blocks[i].x0,0);
            let mut y: Simd<F32,8> = simd_load(&blocks[i].y0,0);
            let mut z: Simd<F32,8> = simd_load(&blocks[i].z0,0);
            if p.x >= 0.0 { x = simd_load(&blocks[i].x1,0); }
            if p.y >= 0.0 { y = simd_load(&blocks[i].y1,0); }
            if p.z >= 0.0 { z = simd_load(&blocks[i].z1,0); }
            let nx: Simd<F32,8> = simd_splat(p.x);
            let ny: Simd<F32,8> = simd_splat(p.y);
            let nz: Simd<F32,8> = simd_splat(p.z);
            let d: Simd<F32,8> = simd_splat(p.distance);
            // Match the scalar support-point test, including points on the plane.
            keep = keep & !(nx * x + ny * y + nz * z + d < zeroes);
        }
        return U32(mask_to_bits(keep));
    }

    fn batch_visible(set: &BatchBounds, view: &BatchFrustum, frame: &mut BatchFrame) -> BatchSpan guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        let n: USize = batch_blocks(set.used);
        assert(n <= len(&frame.masks));
        for i in 0..n { frame.masks[i] = batch_frustum_mask(i,&set.blocks,view); }
        return batch_emit_ids(set,frame);
    }

    fn batch_visible_parallel(pool: &Executor, set: &BatchBounds, view: &BatchFrustum, frame: &mut BatchFrame, grain: USize) -> BatchSpan {
        let n: USize = batch_blocks(set.used);
        parallel_map_into(pool,0,n,grain,batch_frustum_mask,&mut frame.masks,&set.blocks,view);
        return batch_emit_ids(set,frame);
    }
}
