module std.batch

native {
    fn batch_read_u32(i: USize, source: &Buffer<U32>) -> U32 guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        return source[i];
    }

    fn batch_index_offset(i: USize, base: U32, stride: U32) -> U32 guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        return wrapping_add(base,wrapping_mul(U32(i),stride));
    }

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
        return BatchFrame(buffer_aligned<U32>(blocks,64),buffer_aligned<U32>(blocks + 1,64),
            buffer_aligned<U32>(capacity_,64),0,1);
    }

    fn batch_frame_reserve(frame: &mut BatchFrame, capacity_: USize) -> Unit {
        assert(capacity_ <= 4294967295);
        let blocks: USize = batch_blocks(capacity_);
        if blocks > len(&frame.masks) { resize(&mut frame.masks,blocks); }
        if blocks >= len(&frame.offsets) { resize(&mut frame.offsets,blocks + 1); }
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

    // A nonzero ticket owns one slot until cancellation or retirement on the same timeline.
    record BatchTicket repr(C) { index: USize; epoch: U64; }
    record BatchFrameSlot repr(C) { frame: BatchFrame; epoch: U64; retire: U64; }
    record BatchFrameRing repr(C) {
        slots: Buffer<BatchFrameSlot>; cursor: USize; epoch: U64; submitted: U64; completed: U64;
    }

    fn batch_ring(count: USize, capacity_: USize) -> BatchFrameRing {
        assert(count > 0 && count <= 4294967295 && capacity_ <= 4294967295);
        let bytes: USize = size_of<BatchFrameSlot>() + 4 + capacity_ * 4 + batch_blocks(capacity_) * 8;
        let maximum: USize = 18446744073709551615;
        assert(count <= maximum / bytes);
        let mut slots: Buffer<BatchFrameSlot> = buffer<BatchFrameSlot>(0);
        buffer_reserve(&mut slots,count);
        for i in 0..count { push(&mut slots,BatchFrameSlot(batch_frame(capacity_),0,0)); }
        return BatchFrameRing(move slots,0,0,0,0);
    }

    fn batch_acquire(ring: &mut BatchFrameRing) -> BatchTicket guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        let n: USize = len(&ring.slots);
        if ring.epoch == 18446744073709551615 { return BatchTicket(0,0); }
        for i in 0..n {
            let index: USize = (ring.cursor + i) % n;
            if ring.slots[index].epoch == 0 {
                // Explicit resets during recording can also advance the slot generation.
                let last: U64 = ring.slots[index].frame.generation;
                if last > ring.epoch && ring.epoch != 0 {
                    if last == 18446744073709551615 { continue; }
                    ring.epoch = last;
                }
                ring.epoch = ring.epoch + 1;
                ring.slots[index].epoch = ring.epoch;
                ring.slots[index].frame.generation = ring.epoch;
                ring.slots[index].frame.used = 0;
                ring.cursor = (index + 1) % n;
                return BatchTicket(index,ring.epoch);
            }
        }
        return BatchTicket(0,0);
    }

    fn batch_ticket_valid(ring: &BatchFrameRing, ticket: BatchTicket) -> Bool guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        return ticket.epoch != 0 && ticket.index < len(&ring.slots) && ring.slots[ticket.index].epoch == ticket.epoch;
    }

    fn batch_recording(ring: &BatchFrameRing, ticket: BatchTicket) -> Bool guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        return batch_ticket_valid(ring,ticket) && ring.slots[ticket.index].retire == 0;
    }

    fn batch_write_frame(ring: &mut BatchFrameRing, ticket: BatchTicket) -> &mut BatchFrame borrows(ring) guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        assert(batch_recording(ring,ticket));
        return &mut ring.slots[ticket.index].frame;
    }

    fn batch_read_frame(ring: &BatchFrameRing, ticket: BatchTicket) -> &BatchFrame borrows(ring) guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        assert(batch_ticket_valid(ring,ticket));
        return &ring.slots[ticket.index].frame;
    }

    fn batch_submit(ring: &mut BatchFrameRing, ticket: BatchTicket, signal: U64) -> Bool guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        if !batch_recording(ring,ticket) || signal <= ring.submitted || signal <= ring.completed { return false; }
        ring.slots[ticket.index].retire = signal;
        ring.submitted = signal;
        return true;
    }

    fn batch_cancel(ring: &mut BatchFrameRing, ticket: BatchTicket) -> Bool guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        if !batch_recording(ring,ticket) { return false; }
        ring.slots[ticket.index].epoch = 0;
        return true;
    }

    fn batch_retire(ring: &mut BatchFrameRing, completed: U64) -> USize guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        if completed <= ring.completed { return 0; }
        ring.completed = completed;
        let mut released: USize = 0;
        for i in 0..len(&ring.slots) {
            let value: U64 = ring.slots[i].retire;
            if value != 0 && value <= completed {
                ring.slots[i].epoch = 0;
                ring.slots[i].retire = 0;
                released = released + 1;
            }
        }
        return released;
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

    record BatchGroups repr(C) {
        ids: Buffer<U32>; source: Buffer<U32>; inverse: Buffer<U32>;
        offsets: Buffer<U32>; cursors: Buffer<U32>; used: USize;
    }

    fn batch_groups(capacity_: USize, levels: USize) -> BatchGroups {
        assert(capacity_ <= 4294967295 && levels > 0 && levels <= 4294967295);
        return BatchGroups(buffer_aligned<U32>(capacity_,64),buffer_aligned<U32>(capacity_,64),
            buffer_aligned<U32>(capacity_,64),buffer<U32>(levels + 1),buffer<U32>(levels),0);
    }

    fn batch_groups_reserve(groups: &mut BatchGroups, capacity_: USize) -> Unit {
        assert(capacity_ <= 4294967295);
        if capacity_ > len(&groups.ids) { resize(&mut groups.ids,capacity_); }
        if capacity_ > len(&groups.source) { resize(&mut groups.source,capacity_); }
        if capacity_ > len(&groups.inverse) { resize(&mut groups.inverse,capacity_); }
    }

    // Distances and cutoffs use the same units. Equality selects the coarser level.
    fn batch_lod_levels(distances: &Buffer<F32>, n: USize, cuts: &Buffer<F32>, levels: &mut Buffer<U32>) -> Unit guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        let k: USize = len(cuts);
        assert(n <= len(distances) && n <= len(levels) && k <= 4294967295);
        for j in 0..k {
            assert(is_finite(cuts[j]) && cuts[j] >= 0.0 && (j == 0 || cuts[j] > cuts[j - 1]));
        }
        let zeroes: Simd<U32,8> = simd_zero();
        let one: Simd<U32,8> = simd_splat(1);
        for block in 0..(n / 8) {
            let at: USize = block * 8;
            let d: Simd<F32,8> = simd_load(distances,at);
            assert(mask_all_true(d >= simd_zero<Simd<F32,8>>()));
            let mut value: Simd<U32,8> = zeroes;
            for j in 0..k {
                let passed: Mask<8> = d >= simd_splat(cuts[j]);
                if mask_none_true(passed) { break; }
                value = simd_wrapping_add(value,simd_select(passed,one,zeroes));
            }
            simd_store(levels,at,value);
        }
        for i in (n - n % 8)..n {
            let d: F32 = distances[i];
            assert(d >= 0.0);
            let mut value: U32 = 0;
            for j in 0..k {
                if d < cuts[j] { break; }
                value = value + 1;
            }
            levels[i] = value;
        }
    }

    // levels is indexed by sparse entity ID. The two permutations index the input slice.
    fn batch_group_ids(ids: Slice<U32>, levels: &Buffer<U32>, groups: &mut BatchGroups) -> Unit guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        let n: USize = len(ids);
        let k: USize = len(&groups.cursors);
        assert(n <= len(&groups.ids) && n <= len(&groups.source) && n <= len(&groups.inverse));
        assert(n <= 4294967295 && k < len(&groups.offsets));
        groups.used = 0;
        for j in 0..k { groups.offsets[j] = 0; }
        for i in 0..n {
            let lane: USize = USize(levels[USize(ids[i])]);
            assert(lane < k);
            groups.offsets[lane] = groups.offsets[lane] + 1;
        }
        groups.offsets[k] = batch_exclusive_sum_u32(&mut groups.offsets,k,0);
        for j in 0..k { groups.cursors[j] = groups.offsets[j]; }
        for i in 0..n {
            let id: U32 = ids[i];
            let lane: USize = USize(levels[USize(id)]);
            let at: U32 = groups.cursors[lane];
            groups.cursors[lane] = at + 1;
            groups.ids[USize(at)] = id;
            groups.source[USize(at)] = U32(i);
            groups.inverse[i] = at;
        }
        groups.used = n;
    }

    fn batch_group_view(groups: &BatchGroups, level: USize) -> Slice<U32> borrows(groups) guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        assert(level < len(&groups.cursors));
        let start: USize = USize(groups.offsets[level]);
        let end: USize = USize(groups.offsets[level + 1]);
        assert(end <= groups.used);
        return slice(&groups.ids,start,end - start);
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

    fn batch_scan_masks(n: USize, frame: &mut BatchFrame) -> USize guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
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
        return end;
    }

    fn batch_pack_ids(i: USize, blocks: &Buffer<BatchBounds8>, masks: &Buffer<U32>) -> Simd<U32,8> guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        let bits_: U32 = masks[i];
        if bits_ == 0 { return simd_zero(); }
        let ids: Simd<U32,8> = simd_load(&blocks[i].ids,0);
        if bits_ == 255 { return ids; }
        let keep: Mask<8> = mask_from_bits(U64(bits_));
        return simd_compress(keep,ids);
    }

    fn batch_emit_ids(set: &BatchBounds, frame: &mut BatchFrame) -> BatchSpan guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        let n: USize = batch_blocks(set.used);
        let first: USize = frame.used;
        let end: USize = batch_scan_masks(n,frame);
        for i in 0..n {
            let bits_: U32 = frame.masks[i];
            if bits_ != 0 {
                let ids: Simd<U32,8> = batch_pack_ids(i,&set.blocks,&frame.masks);
                let at: USize = USize(frame.offsets[i]);
                if bits_ == 255 {
                    simd_store(&mut frame.ids,at,ids);
                } else {
                    let keep: Mask<8> = mask_from_bits(U64(bits_));
                    let active: Mask<8> = mask_from_count(mask_count(keep));
                    simd_masked_store(&mut frame.ids,at,active,ids);
                }
            }
        }
        frame.used = end;
        return BatchSpan(first,end - first,frame.generation);
    }

    fn batch_emit_ids_parallel(pool: &Executor, set: &BatchBounds, frame: &mut BatchFrame, grain: USize) -> BatchSpan {
        let n: USize = batch_blocks(set.used);
        // Older manually assembled frames have no room for the final sentinel.
        if n <= grain || n == len(&frame.offsets) { return batch_emit_ids(set,frame); }
        let first: USize = frame.used;
        let end: USize = batch_scan_masks(n,frame);
        frame.offsets[n] = U32(end);
        if end != first {
            parallel_scatter_into(pool,&frame.offsets,n,grain,batch_pack_ids,&mut frame.ids,&set.blocks,&frame.masks);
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
        return batch_emit_ids_parallel(pool,set,frame,grain);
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
        return batch_emit_ids_parallel(pool,set,frame,grain);
    }

    record BatchDrawIndexed repr(C) {
        indexCount: U32; instanceCount: U32; firstIndex: U32; vertexOffsetBits: U32; firstInstance: U32;
    }

    // Non-cluster draws use a 16-word instance stride. Preserve the four static template words.
    fn batch_emit_draw(choices: &Buffer<U32>, n: USize, lod: U32, base: U32, command: &mut BatchDrawIndexed, frame: &mut BatchFrame) -> BatchSpan guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        assert(n <= len(choices) && (n == 0 || n - 1 <= (USize(4294967295) - USize(base)) / 16));
        let start: USize = frame.used;
        let mut next: USize = start;
        let target: Simd<U32,8> = simd_splat(lod);
        let deltas: Simd<U32,8> = simd_iota<Simd<U32,8>>() * simd_splat(16);
        for block in 0..(n / 8) {
            let at: USize = block * 8;
            let x: Simd<U32,8> = simd_load(choices,at);
            let keep: Mask<8> = x == target;
            if mask_none_true(keep) { continue; }
            let ids: Simd<U32,8> = simd_wrapping_add(deltas,simd_splat(batch_index_offset(at,base,16)));
            let count: USize = mask_count(keep);
            if count == 8 { simd_store(&mut frame.ids,next,ids); }
            else { simd_masked_store(&mut frame.ids,next,mask_from_count<Mask<8>>(count),simd_compress(keep,ids)); }
            next = next + count;
        }
        for i in (n - n % 8)..n {
            if choices[i] == lod {
                frame.ids[next] = batch_index_offset(i,base,16);
                next = next + 1;
            }
        }
        frame.used = next;
        command.instanceCount = U32(next - start);
        return BatchSpan(start,next - start,frame.generation);
    }

    record BatchMat4 repr(C) { values: Array<F32,16>; }
    record BatchSkin4 repr(C) { joints: Array<U32,4>; weights: Array<F32,4>; }

    fn batch_skin_accumulate(joints: &Buffer<BatchMat4>, skin: BatchSkin4, initial: Simd<F32,16>) -> Simd<F32,16> guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        let mut sum: Simd<F32,16> = initial;
        for j in 0..4 {
            let weight: F32 = skin.weights[j];
            if weight <= 0.0 { continue; }
            let m: Simd<F32,16> = simd_load(&joints[USize(skin.joints[j])].values,0);
            sum = sum + m * simd_splat(weight);
        }
        return sum;
    }

    fn batch_skin_matrix(i: USize, joints: &Buffer<BatchMat4>, primary: &Buffer<BatchSkin4>, extra: &Buffer<BatchSkin4>) -> BatchMat4 guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        let mut sum: Simd<F32,16> = batch_skin_accumulate(joints,primary[i],simd_zero<Simd<F32,16>>());
        if i < len(extra) { sum = batch_skin_accumulate(joints,extra[i],sum); }
        let mut result: BatchMat4 = zero<BatchMat4>();
        simd_store(&mut result.values,0,sum);
        return result;
    }

    fn batch_skin_matrices(joints: &Buffer<BatchMat4>, primary: &Buffer<BatchSkin4>, extra: &Buffer<BatchSkin4>, out: &mut Buffer<BatchMat4>) -> Unit guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        assert(len(out) >= len(primary));
        for i in 0..len(primary) { out[i] = batch_skin_matrix(i,joints,primary,extra); }
    }

    record BatchSweep repr(C) {
        keys: Buffer<U32>; order: Buffer<U32>; temp: Buffer<U32>; bins: Buffer<U32>;
        blocks: Buffer<BatchBounds8>;
    }

    fn batch_sweep(capacity_: USize) -> BatchSweep {
        assert(capacity_ <= 4294967295);
        return BatchSweep(buffer<U32>(capacity_),buffer<U32>(capacity_),buffer<U32>(capacity_),
            buffer<U32>(256),buffer<BatchBounds8>(batch_blocks(capacity_)));
    }

    fn batch_sweep_reserve(sweep: &mut BatchSweep, capacity_: USize) -> Unit {
        assert(capacity_ <= 4294967295);
        let blocks: USize = batch_blocks(capacity_);
        if capacity_ > len(&sweep.keys) { resize(&mut sweep.keys,capacity_); }
        if capacity_ > len(&sweep.order) { resize(&mut sweep.order,capacity_); }
        if capacity_ > len(&sweep.temp) { resize(&mut sweep.temp,capacity_); }
        if blocks > len(&sweep.blocks) { resize(&mut sweep.blocks,blocks); }
    }

    fn batch_radix_step(keys: &Buffer<U32>, input: &Buffer<U32>, n: USize, shift: U32, bins: &mut Buffer<U32>, output: &mut Buffer<U32>) -> Unit guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        for j in 0..256 { bins[j] = 0; }
        for i in 0..n {
            let digit: USize = USize((keys[USize(input[i])] >> shift) & U32(255));
            bins[digit] = bins[digit] + 1;
        }
        batch_exclusive_sum_u32(bins,256,0);
        for i in 0..n {
            let slot: U32 = input[i];
            let digit: USize = USize((keys[USize(slot)] >> shift) & U32(255));
            let at: U32 = bins[digit];
            output[USize(at)] = slot;
            bins[digit] = at + 1;
        }
    }

    // Stable X sweep. Both encodings of zero have the same sort key.
    fn batch_sweep_repack(set: &BatchBounds, sweep: &mut BatchSweep) -> Bool guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        assert(set.used <= len(&sweep.keys));
        let mut n: USize = 0;
        let mut sorted: Bool = true;
        let mut previous: U32 = 0;
        for i in 0..set.used {
            let k: USize = i % 8;
            if (set.blocks[i / 8].live & (U32(1) << U32(k))) == 0 { continue; }
            let x: F32 = set.blocks[i / 8].x0[k];
            let mut key: U32 = 2147483648;
            if x < 0.0 { key = ~bits(x); }
            if x > 0.0 { key = key | bits(x); }
            sweep.keys[i] = key;
            sweep.order[n] = U32(i);
            if key < previous { sorted = false; }
            previous = key;
            n = n + 1;
        }
        if sorted && n == set.used { return false; }
        if !sorted {
            for j in 0..2 {
                let shift: U32 = U32(j) * 16;
                batch_radix_step(&sweep.keys,&sweep.order,n,shift,&mut sweep.bins,&mut sweep.temp);
                batch_radix_step(&sweep.keys,&sweep.temp,n,shift + 8,&mut sweep.bins,&mut sweep.order);
            }
        }
        for j in 0..n {
            let i: USize = USize(sweep.order[j]);
            let block: USize = i / 8;
            let k: USize = i % 8;
            let a: BatchAabb = BatchAabb(set.blocks[block].x0[k],set.blocks[block].y0[k],set.blocks[block].z0[k],
                set.blocks[block].x1[k],set.blocks[block].y1[k],set.blocks[block].z1[k]);
            if j % 8 == 0 { sweep.blocks[j / 8].live = 0; }
            batch_write_bounds(&mut sweep.blocks[j / 8],j % 8,set.blocks[block].ids[k],a);
        }
        return true;
    }

    // Each unordered pair is visited once. Return the required length even for a short output.
    fn batch_broadphase(set: &BatchBounds, sweep: &mut BatchSweep, out: &mut Buffer<U64>) -> USize guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        if set.live < 2 { return 0; }
        if batch_sweep_repack(set,sweep) { return batch_sweep_pairs(&sweep.blocks,set.live,out); }
        return batch_sweep_pairs(&set.blocks,set.live,out);
    }

    fn batch_sweep_pairs(source: &Buffer<BatchBounds8>, n: USize, out: &mut Buffer<U64>) -> USize guarantees(NoAlloc, NoBlocking, NoIO, BoundedWork, ThreadSafe) {
        if n < 2 { return 0; }
        let blocks: USize = batch_blocks(n);
        let mut total: USize = 0;
        for i in 0..(n - 1) {
            let b: USize = i / 8;
            let k: USize = i % 8;
            let id: U32 = source[b].ids[k];
            let a: BatchAabb = BatchAabb(source[b].x0[k],source[b].y0[k],source[b].z0[k],
                source[b].x1[k],source[b].y1[k],source[b].z1[k]);
            let mut first: USize = (i + 1) % 8;
            for j in ((i + 1) / 8)..blocks {
                if source[j].x0[first] > a.x1 { break; }
                let hits: U32 = batch_overlap_mask(j,source,a) & (U32(255) << U32(first));
                first = 0;
                if hits == 0 { continue; }
                let mask: Mask<8> = mask_from_bits(U64(hits));
                let count: USize = mask_count(mask);
                if total < len(out) {
                    let ids: Simd<U32,8> = simd_load(&source[j].ids,0);
                    let packed: Simd<U32,8> = simd_compress(mask,ids);
                    for t in 0..count {
                        if total + t >= len(out) { break; }
                        let other: U32 = simd_extract_lane(packed,t);
                        if id < other { out[total + t] = (U64(id) << 32) | U64(other); }
                        else { out[total + t] = (U64(other) << 32) | U64(id); }
                    }
                }
                total = total + count;
            }
        }
        return total;
    }
}
