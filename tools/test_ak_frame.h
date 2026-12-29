// Included by test_batch_vulkan.c to reuse the Vulkan loader, allocation,
// pipeline, descriptor and submission helpers of the stand-alone oracle.
enum {
    AK_HEADER = 20, AK_TILES = 6352, AK_JOBS = 6960, AK_CHOICES = 7168,
    AK_OBJECTS = 9408, AK_TREE = 42304, AK_COMMANDS = 42400,
    AK_LIST = 42800, AK_MAX_LIST = 6 * 2048, AK_OBSERVED = AK_LIST + AK_MAX_LIST + 1,
    AK_TERRAIN = AK_OBSERVED + AK_MAX_LIST + 1, AK_DEPTH = AK_TERRAIN + 16,
    AK_WORDS = AK_DEPTH + 16384, AK_BYTES = (AK_HEADER + AK_WORDS) * 4,
    AK_FIRST = 1, AK_SPLIT = 2048, AK_GUARD = 0x7abcdef0
};

typedef struct {
    VkPipelineLayout layout;
    VkFramebuffer framebuffer;
    VkRenderPass pass;
    VkPipeline vertex;
    Storage scene, indices;
    uint32_t max_draws;
} FrameProbe;

static FrameProbe frame_probe(VkDescriptorSetLayout set, const char *path, uint32_t max_draws) {
    FrameProbe f = { .max_draws = max_draws };
    f.scene = make_storage(AK_BYTES, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT | VK_BUFFER_USAGE_INDIRECT_BUFFER_BIT);
    f.indices = make_storage(128 * 4, VK_BUFFER_USAGE_INDEX_BUFFER_BIT);
    for (uint32_t i = 0; i < 128; ++i) f.indices.mapped[i] = 13 + i % 3;
    VkDescriptorBufferInfo info = {f.scene.buffer, 0, VK_WHOLE_SIZE};
    VkWriteDescriptorSet write = {
        TYPE(WRITE_DESCRIPTOR_SET), .dstSet = descriptor, .dstBinding = 4, .descriptorCount = 1,
        .descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, .pBufferInfo = &info
    };
    vkUpdateDescriptorSets(device, 1, &write, 0, NULL);
    VkPushConstantRange push = {.stageFlags = VK_SHADER_STAGE_VERTEX_BIT, .size = 12};
    VkPipelineLayoutCreateInfo layout_info = {
        TYPE(PIPELINE_LAYOUT_CREATE_INFO), .setLayoutCount = 1, .pSetLayouts = &set,
        .pushConstantRangeCount = 1, .pPushConstantRanges = &push
    };
    VK(vkCreatePipelineLayout(device, &layout_info, NULL, &f.layout));
    VkSubpassDescription subpass = {.pipelineBindPoint = VK_PIPELINE_BIND_POINT_GRAPHICS};
    VkRenderPassCreateInfo pass = {TYPE(RENDER_PASS_CREATE_INFO), .subpassCount = 1, .pSubpasses = &subpass};
    VK(vkCreateRenderPass(device, &pass, NULL, &f.pass));
    VkFramebufferCreateInfo fb = {
        TYPE(FRAMEBUFFER_CREATE_INFO), .renderPass = f.pass, .width = 1, .height = 1, .layers = 1
    };
    VK(vkCreateFramebuffer(device, &fb, NULL, &f.framebuffer));
    VkPipelineShaderStageCreateInfo stage = {
        TYPE(PIPELINE_SHADER_STAGE_CREATE_INFO), .stage = VK_SHADER_STAGE_VERTEX_BIT,
        .module = shader_module(path), .pName = "main"
    };
    VkPipelineVertexInputStateCreateInfo input = {TYPE(PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO)};
    VkPipelineInputAssemblyStateCreateInfo assembly = {
        TYPE(PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO), .topology = VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST
    };
    VkPipelineRasterizationStateCreateInfo raster = {
        TYPE(PIPELINE_RASTERIZATION_STATE_CREATE_INFO), .rasterizerDiscardEnable = VK_TRUE, .lineWidth = 1
    };
    VkGraphicsPipelineCreateInfo pipeline_info = {
        TYPE(GRAPHICS_PIPELINE_CREATE_INFO), .layout = f.layout, .renderPass = f.pass,
        .stageCount = 1, .pStages = &stage, .pVertexInputState = &input,
        .pInputAssemblyState = &assembly, .pRasterizationState = &raster
    };
    VK(vkCreateGraphicsPipelines(device, VK_NULL_HANDLE, 1, &pipeline_info, NULL, &f.vertex));
    vkDestroyShaderModule(device, stage.module, NULL);
    return f;
}

enum Case { FULL, OUTSIDE, MIXED, EQUAL_DEPTH, MESHLET, GRASS, HIZ, TERRAIN };

typedef struct {
    uint32_t n, phase, planes;
    enum Case kind;
} FrameCase;

typedef struct {
    uint32_t tiles, levels, stride, jobs, commands, capacity;
} Packet;

static uint32_t fbits(float x) {
    uint32_t bits;
    memcpy(&bits, &x, sizeof(bits));
    return bits;
}

static uint32_t lod_id(uint32_t level) {
    return level < 3 ? level : level + 2;
}

// Match ak_gpu_tiles and ak_gpu_section, including padded final mask words.
// Work.first skips a leading unused job and classification tile.
static Packet make_packet(uint32_t *raw, FrameCase c) {
    memset(raw, 0, AK_BYTES);
    raw[0] = 1;
    raw[1] = AK_HEADER;
    uint32_t *p = raw + AK_HEADER;
    p[3] = AK_TILES;
    p[4] = p[5] = fbits(1);
    p[6] = fbits(.1f);
    p[7] = fbits(500);
    p[3110] = c.n;
    p[3112] = AK_DEPTH;
    p[3113] = fbits(1.5f);
    p[3114] = AK_JOBS;
    for (uint32_t i = AK_LIST; i < AK_TERRAIN; ++i) p[i] = AK_GUARD;
    for (uint32_t i = 0; i < 2080; ++i) p[AK_CHOICES + i] = AK_GUARD;

    if (c.kind == TERRAIN) {
        uint32_t *job = p + AK_JOBS + AK_FIRST * 20;
        job[1] = c.n;
        job[2] = AK_CHOICES;
        job[3] = AK_COMMANDS;
        job[4] = AK_LIST;
        job[5] = AK_OBJECTS;
        job[6] = 3;
        job[8] = (uint32_t)-13;
        job[9] = UINT32_MAX;
        job[12] = AK_TERRAIN;
        p[AK_CHOICES] = 0;
        for (uint32_t i = 0; i < c.n; ++i) {
            uint32_t *patch = p + AK_OBJECTS + i * 37;
            patch[9] = fbits(1);
            patch[11] = (i % 7 == 0);
            patch[12] = fbits(i % 4 == 3 ? 900 : 0);
            patch[14] = fbits(5 + 35 * (i % 4));
            patch[16] = patch[17] = patch[18] = fbits(.5f);
            for (uint32_t j = 0; j < 3; ++j) {
                patch[19 + j * 3] = 3 + j * 9;
                patch[20 + j * 3] = 9 - j * 3;
                patch[21 + j * 3] = fbits(.08f * j);
            }
        }
        return (Packet){ .jobs = 1, .commands = c.n, .capacity = c.n };
    }

    bool split = c.n > AK_SPLIT;
    uint32_t tiles = (c.n + 63) / 64;
    uint32_t levels = split ? 1 : c.kind == GRASS ? 6 : 3;
    uint32_t stride = c.planes ? tiles * 2 : 0;
    uint32_t jobs = split ? 2 : levels;
    if (c.kind == HIZ) {
        p[1] = 1;
        p[3115] = 1;
        p[3117] = fbits(.1f);
        for (unsigned i = 0; i < 16384; ++i) p[AK_DEPTH + i] = fbits(-.0025f);
    }
    p[AK_TREE + 13] = 1;
    for (uint32_t i = 0; i < c.n; ++i) {
        uint32_t *obj = p + AK_OBJECTS + i * 16;
        float z = 5 + 31 * (i % 8);
        float x = i % 6 == 5 ? 600 : 0;
        if (c.kind == FULL || c.kind == OUTSIDE) { z = 8; x = c.kind == OUTSIDE ? 600 : 0; }
        if (c.kind == EQUAL_DEPTH || c.kind == MESHLET) {
            z = 8;
            x = i % 32 == 31 || i == c.n - 1 ? 0 : i % 2 ? 8 : 600;
        }
        obj[3] = fbits(1);
        obj[4] = obj[12] = fbits(x);
        obj[6] = obj[14] = fbits(z);
        obj[7] = fbits(.8f);
        obj[8] = obj[9] = obj[10] = fbits(1);
        obj[11] = (i << 8) | (i % 23 == 0);
        obj[15] = AK_TREE;
    }
    for (uint32_t i = 0; i < tiles; ++i) {
        uint32_t *tile = p + AK_TILES + (AK_FIRST + i) * 16;
        tile[0] = AK_OBJECTS + i * 1024;
        tile[1] = c.n - 64 * i < 64 ? c.n - 64 * i : 64;
        tile[2] = levels;
        tile[3] = AK_CHOICES + i * (stride ? 2 : 64);
        tile[4] = fbits(.08f);
        tile[5] = fbits(.27f);
        tile[6] = c.kind == GRASS ? 4 : 1;
        tile[7] = c.kind == GRASS ? 2 : c.kind == OUTSIDE ? 1 : 0;
        tile[8] = tile[9] = tile[10] = fbits(.5f);
        tile[11] = fbits(600);
        tile[13] = fbits(8);
        tile[14] = fbits(2);
        tile[15] = stride;
    }
    for (uint32_t j = 0; j < jobs; ++j) {
        uint32_t *job = p + AK_JOBS + (AK_FIRST + j) * 20;
        uint32_t first = split ? j * AK_SPLIT : 0;
        uint32_t level = split ? 0 : j;
        job[0] = AK_OBJECTS + first * 16;
        job[1] = c.n - first > AK_SPLIT ? AK_SPLIT : c.n - first;
        job[2] = AK_CHOICES + level * stride + (stride ? first / 32 : first);
        job[3] = AK_COMMANDS + j * 5;
        job[5] = split ? first : j * c.n;
        job[4] = AK_LIST + job[5];
        job[6] = 3 + j * 9;
        job[7] = 3 + 3 * (j % 3);
        job[8] = (uint32_t)-13;
        job[9] = lod_id(level);
        job[10] = c.kind == MESHLET && level == 0;
        job[11] = c.planes;
        job[12] = fbits(2);
        job[16] = job[17] = job[18] = fbits(.25f);
    }
    return (Packet){ tiles, levels, stride, jobs, jobs, c.n * levels };
}

static void frame_barrier(VkPipelineStageFlags from, VkAccessFlags written,
                          VkPipelineStageFlags to, VkAccessFlags access) {
    VkMemoryBarrier barrier = {TYPE(MEMORY_BARRIER), .srcAccessMask = written, .dstAccessMask = access};
    vkCmdPipelineBarrier(cmd, from, to, 0, 1, &barrier, 0, NULL, 0, NULL);
}

static void frame_dispatch(uint32_t phase, uint32_t count) {
    const uint32_t work[] = {phase, AK_FIRST, 1920, 1080};
    vkCmdPushConstants(cmd, layout, VK_SHADER_STAGE_COMPUTE_BIT, 0, sizeof(work), work);
    vkCmdDispatch(cmd, count, 1, 1);
}

// No host access, resubmit, staging copy or idle wait between passes.
static void record_frame(FrameProbe *f, VkPipeline select, VkPipeline emit, FrameCase c, Packet packet) {
    const VkPipelineStageFlags compute = VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT;
    const VkPipelineStageFlags vertex = VK_PIPELINE_STAGE_VERTEX_SHADER_BIT;
    const VkAccessFlags rw = VK_ACCESS_SHADER_WRITE_BIT | VK_ACCESS_SHADER_READ_BIT;
    begin_commands();
    frame_barrier(VK_PIPELINE_STAGE_HOST_BIT, VK_ACCESS_HOST_WRITE_BIT,
                  compute | vertex | VK_PIPELINE_STAGE_VERTEX_INPUT_BIT, rw | VK_ACCESS_INDEX_READ_BIT);
    vkCmdBindPipeline(cmd, VK_PIPELINE_BIND_POINT_COMPUTE, select);
    vkCmdBindDescriptorSets(cmd, VK_PIPELINE_BIND_POINT_COMPUTE, layout, 0, 1, &descriptor, 0, NULL);
    if (packet.tiles) {
        frame_dispatch(1, packet.tiles);
        frame_barrier(compute, VK_ACCESS_SHADER_WRITE_BIT, compute, rw);
    }
    if (packet.jobs) {
        if (select != emit) vkCmdBindPipeline(cmd, VK_PIPELINE_BIND_POINT_COMPUTE, emit);
        frame_dispatch(c.phase, packet.jobs);
        frame_barrier(compute, VK_ACCESS_SHADER_WRITE_BIT,
                      VK_PIPELINE_STAGE_DRAW_INDIRECT_BIT | vertex,
                      VK_ACCESS_INDIRECT_COMMAND_READ_BIT | VK_ACCESS_SHADER_READ_BIT);
        VkRenderPassBeginInfo begin = {
            TYPE(RENDER_PASS_BEGIN_INFO), .renderPass = f->pass, .framebuffer = f->framebuffer,
            .renderArea = {.extent = {1, 1}}
        };
        vkCmdBeginRenderPass(cmd, &begin, VK_SUBPASS_CONTENTS_INLINE);
        vkCmdBindPipeline(cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, f->vertex);
        vkCmdBindDescriptorSets(cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, f->layout, 0, 1, &descriptor, 0, NULL);
        vkCmdBindIndexBuffer(cmd, f->indices.buffer, 0, VK_INDEX_TYPE_UINT32);
        for (uint32_t j = 0; j < packet.commands;) {
            uint32_t count = packet.commands - j;
            if (count > f->max_draws) count = f->max_draws;
            uint32_t shift = 0;
            if (c.phase == 2) {
                count = 1;
                shift = j * (c.kind == TERRAIN ? 1 : c.n > AK_SPLIT ? AK_SPLIT : c.n);
            }
            const uint32_t push[] = {AK_LIST + shift, AK_OBSERVED + shift, packet.capacity - shift};
            vkCmdPushConstants(cmd, f->layout, VK_SHADER_STAGE_VERTEX_BIT, 0, sizeof(push), push);
            vkCmdDrawIndexedIndirect(cmd, f->scene.buffer, (AK_HEADER + AK_COMMANDS + 5 * j) * 4, count, 20);
            j += count;
        }
        vkCmdEndRenderPass(cmd);
    }
    finish_commands(compute | vertex);
}

static void equal_words(FrameCase c, const char *what, const uint32_t *a, const uint32_t *b, uint32_t n) {
    for (uint32_t i = 0; i < n; ++i) if (a[i] != b[i]) {
        fprintf(stderr, "AK frame n=%u phase=%u planes=%u case=%u %s[%u] expected %08x got %08x\n",
                c.n, c.phase, c.planes, c.kind, what, i, a[i], b[i]);
        exit(1);
    }
}

// Always use uncompressed reference choices, including clusters. This
// catches older shader paths that ignored meshlet tests for bit planes.
static void compare_records(FrameCase c, Packet packet, const uint32_t *ref, const uint32_t *got) {
    equal_words(c, "LOD counters", ref + 24, got + 24, 5);
    equal_words(c, "cluster and draw counters", ref + 3104, got + 3104, 4);
    equal_words(c, "terrain counters", ref + AK_TERRAIN, got + AK_TERRAIN, 8);
    equal_words(c, "command", ref + AK_COMMANDS, got + AK_COMMANDS, 5 * packet.commands + 1);
    equal_words(c, "visible", ref + AK_LIST, got + AK_LIST, packet.capacity + 1);
    equal_words(c, "vertex reads", ref + AK_OBSERVED, got + AK_OBSERVED, packet.capacity + 1);
    if (c.kind == TERRAIN) return;
    require(got[24] + got[25] + got[26] + got[27] + got[28] == c.n, "Bad LOD total");
    if (!packet.stride) {
        equal_words(c, "choices", ref + AK_CHOICES, got + AK_CHOICES, c.n + 1);
    } else {
        for (uint32_t j = 0; j < packet.levels; ++j) {
            for (uint32_t k = 0; k < packet.stride; ++k) {
                uint32_t bits = 0;
                for (uint32_t i = 32 * k; i < c.n && i < 32 * (k + 1); ++i)
                    if (ref[AK_CHOICES + i] == lod_id(j)) bits |= 1u << (i % 32);
                equal_words(c, "plane", &bits, got + AK_CHOICES + j * packet.stride + k, 1);
            }
        }
        require(got[AK_CHOICES + packet.levels * packet.stride] == AK_GUARD, "Plane tail overwritten");
    }
}

static uint32_t check_vertex_reads(FrameCase c, Packet packet, const uint32_t *got) {
    uint32_t draws = 0, instances = 0, triangles = 0;
    for (uint32_t j = 0; j < packet.commands; ++j) {
        const uint32_t *draw = got + AK_COMMANDS + j * 5;
        const uint32_t *job = got + AK_JOBS + (AK_FIRST + (c.kind == TERRAIN ? 0 : j)) * 20;
        uint32_t first = c.kind == TERRAIN ? j : job[5];
        uint32_t limit = c.kind == TERRAIN ? 1 : job[1];
        require(draw[0] != 0 && draw[1] <= limit && draw[3] == (uint32_t)-13 &&
                draw[4] == (c.phase == 3 ? first : 0), "Bad indirect draw arguments");
        const uint32_t *list = got + AK_LIST + first;
        const uint32_t *observed = got + AK_OBSERVED + first;
        equal_words(c, "vertex/list", list, observed, draw[1]);
        for (uint32_t i = 0; i < draw[1]; ++i) {
            if (c.kind == TERRAIN) require(list[i] == AK_OBJECTS + j * 37, "Wrong terrain patch");
            else require(list[i] >= job[0] && list[i] < job[0] + limit * 16 &&
                         (list[i] - job[0]) % 16 == 0 && (!i || list[i - 1] < list[i]),
                         "Invalid or unstable instance order");
        }
        for (uint32_t i = draw[1]; i < limit; ++i)
            require(observed[i] == AK_GUARD && (c.kind == TERRAIN || list[i] == AK_GUARD),
                    "Writes beyond the active range");
        draws += draw[1] != 0;
        instances += draw[1];
        triangles += draw[1] * (draw[0] / 3);
    }
    require(draws == got[3106] && triangles == got[3107], "Invalid indirect statistics");
    if (c.kind == FULL) require(instances == c.n, "Full visibility mismatch");
    if (c.kind == OUTSIDE) require(!instances, "Rejected tile still visible");
    if (c.kind == MESHLET && c.n > 2) require(got[3104] && got[3105], "No meshlet rejection");
    if (c.kind == HIZ && c.n > 2) require(got[28], "No Hi-Z rejection");
    return instances;
}

static void check_graph_variant(FrameProbe f, VkPipeline original, const char *candidate, bool emit_only) {
    VkPipeline optimized = pipeline(candidate);
    VkPipeline classify = emit_only ? original : optimized;
    const uint32_t counts[] = {1, 2, 31, 32, 33, 63, 64, 65, 127, 129, 2047, 2048, 2049};
    uint32_t *ref = malloc(AK_WORDS * sizeof(uint32_t));
    require(ref != NULL, "No frame comparison memory");
    uint32_t *got = f.scene.mapped + AK_HEADER;
    unsigned frames = 0, draws = 0, reads = 0;
    for (uint32_t phase = 2; phase <= 3; ++phase) {
        FrameCase empty = {0, phase, 0, FULL};
        Packet packet = make_packet(f.scene.mapped, empty);
        record_frame(&f, classify, optimized, empty, (Packet){0});
        require(got[AK_COMMANDS] == 0 && got[AK_LIST] == AK_GUARD, "Empty graph wrote output");
        // The old prefix[blocks-1] is undefined on empty input. Test only the new guard.
        record_frame(&f, classify, optimized, empty, packet);
        check_vertex_reads(empty, packet, got);
        for (enum Case kind = FULL; kind <= TERRAIN; ++kind) {
            for (unsigned k = 0; k < COUNT(counts); ++k) {
                uint32_t n = counts[k];
                if (kind == TERRAIN && n > 64) continue;
                FrameCase c = {n, phase, 0, kind};
                Packet standard = make_packet(f.scene.mapped, c);
                record_frame(&f, original, original, c, standard);
                memcpy(ref, got, AK_WORDS * sizeof(uint32_t));
                for (c.planes = 0; c.planes < (kind == TERRAIN ? 1u : 2u); ++c.planes) {
                    Packet test = make_packet(f.scene.mapped, c);
                    record_frame(&f, classify, optimized, c, test);
                    compare_records(c, test, ref, got);
                    reads += check_vertex_reads(c, test, got);
                    ++frames;
                    draws += test.commands;
                }
            }
        }
    }
    printf("%s AK selectLod -> emitDraw -> DrawIndexedIndirect PASS %u frames, %u commands, "
           "%u vertex lookups, empty and explicit zero guards\n", candidate, frames, draws, reads);
    free(ref);
    vkDestroyPipeline(device, optimized, NULL);
}

static void compare_graph(VkDescriptorSetLayout set, const char *baseline, const char *candidate,
                          const char *vertex, bool emit_only, uint32_t max_draws, const char *subgroup) {
    FrameProbe f = frame_probe(set, vertex, max_draws);
    VkPipeline original = pipeline(baseline);
    check_graph_variant(f, original, candidate, emit_only);
    if (subgroup) check_graph_variant(f, original, subgroup, emit_only);
    vkDestroyPipeline(device, original, NULL);
    vkDestroyPipeline(device, f.vertex, NULL);
    vkDestroyPipelineLayout(device, f.layout, NULL);
    vkDestroyFramebuffer(device, f.framebuffer, NULL);
    vkDestroyRenderPass(device, f.pass, NULL);
    release(f.indices);
    release(f.scene);
}
