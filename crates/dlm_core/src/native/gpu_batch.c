
/* One owner, one ordered Vulkan queue. Only the frame fence grants reuse of
 * its staging ranges, descriptors and command pool. Device slots persist. */
#if !defined(_WIN32) && !defined(__linux__)
#error std.batch_gpu requires the Windows or Linux Vulkan loader
#else
enum { DG_FRAMES = 8, DG_PASSES = 32, DG_SLOTS = 32, DG_PROGRAMS = 32 };
enum { DG_MAP, DG_MASK, DG_REDUCE, DG_SCAN, DG_COMPACT };

typedef struct {
    VkCommandPool pool;
    VkCommandBuffer command;
    VkDescriptorSet sets[DG_PASSES];
    VkFence fence;
    DmAllocation upload, download, retired[DG_SLOTS];
    uint32_t up, down, passes, garbage;
    uint64_t ticket;
    bool dropped, complete;
} DgFrame;

typedef struct {
    DmAllocation data;
    DgFrame *last;
    uint32_t capacity;
} DgSlot;

typedef struct {
    VkPipeline pipeline;
    uint32_t mode, inputs, params;
} DgProgram;

typedef struct {
    DmRuntime vk;
    DmDevice *d;
    VkPipelineLayout layout;
    VkDescriptorPool descriptors;
    PFN_vkCmdFillBuffer fill;
    DgFrame frames[DG_FRAMES], *record;
    DgSlot slots[DG_SLOTS];
    DgProgram programs[DG_PROGRAMS];
    uint64_t serial;
    uint32_t frame_count, stage_words, program_count, features, width;
    uint32_t used[DG_SLOTS], pending[DG_SLOTS], touched, reads, writes;
    bool failed;
} DgStream;

void dlm_gpu_close(void *handle) {
    DgStream *s = handle;
    if (!s) return;
    DmDevice *d = s->d;
    if (d) {
        d->DeviceWaitIdle(d->device);
        for (uint32_t i = 0; i < s->frame_count; ++i) {
            DgFrame *f = &s->frames[i];
            if (f->pool) d->DestroyCommandPool(d->device, f->pool, NULL);
            if (f->fence) d->DestroyFence(d->device, f->fence, NULL);
            dm_free_allocation(d, &f->upload);
            dm_free_allocation(d, &f->download);
            for (uint32_t k = 0; k < f->garbage; ++k) dm_free_allocation(d, &f->retired[k]);
        }
        if (s->descriptors) d->DestroyDescriptorPool(d->device, s->descriptors, NULL);
        for (uint32_t i = 0; i < DG_SLOTS; ++i) dm_free_allocation(d, &s->slots[i].data);
        for (uint32_t i = 0; i < s->program_count; ++i)
            d->DestroyPipeline(d->device, s->programs[i].pipeline, NULL);
        if (s->layout) d->DestroyPipelineLayout(d->device, s->layout, NULL);
    }
    dm_release_runtime(&s->vk);
    free(s);
}

static bool dg_frame_init(DgStream *s, DgFrame *f) {
    DmDevice *d = s->d;
    VkCommandPoolCreateInfo pool = {
        .sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO, .queueFamilyIndex = d->family
    };
    if (d->CreateCommandPool(d->device, &pool, NULL, &f->pool) != VK_SUCCESS) return false;
    VkCommandBufferAllocateInfo cmd = {
        .sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, .commandPool = f->pool,
        .level = VK_COMMAND_BUFFER_LEVEL_PRIMARY, .commandBufferCount = 1
    };
    VkFenceCreateInfo fence = { .sType = VK_STRUCTURE_TYPE_FENCE_CREATE_INFO };
    VkDescriptorSetLayout layouts[DG_PASSES];
    for (uint32_t i = 0; i < DG_PASSES; ++i) layouts[i] = d->descriptors;
    VkDescriptorSetAllocateInfo sets = {
        .sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO, .descriptorPool = s->descriptors,
        .descriptorSetCount = DG_PASSES, .pSetLayouts = layouts
    };
    size_t bytes = (size_t)s->stage_words * 4;
    return d->AllocateCommandBuffers(d->device, &cmd, &f->command) == VK_SUCCESS
        && d->CreateFence(d->device, &fence, NULL, &f->fence) == VK_SUCCESS
        && d->AllocateDescriptorSets(d->device, &sets, f->sets) == VK_SUCCESS
        && dm_alloc_buffer(d, &f->upload, bytes, VK_BUFFER_USAGE_TRANSFER_SRC_BIT,
                           VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT, false)
        && dm_alloc_buffer(d, &f->download, bytes, VK_BUFFER_USAGE_TRANSFER_DST_BIT,
                           VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT, true);
}

void *dlm_gpu_open(uint32_t frames, uint32_t words) {
    uint32_t requested;
    DmBackend backend = dm_backend();
    if (!frames || frames > DG_FRAMES || !words || words > UINT32_MAX / 4
        || backend == DM_BACKEND_CPU || !dm_device_override(&requested)) return NULL;
    DgStream *s = calloc(1, sizeof(*s));
    if (!s) return NULL;
    if (!dm_init_runtime(&s->vk)) goto fail;
    for (uint32_t i = 0; i < s->vk.count; ++i) {
        DmDevice *d = &s->vk.devices[i];
        if ((requested != UINT32_MAX && d->index != requested)
            || (backend == DM_BACKEND_HARDWARE && dm_rank(d) < 3) || (backend == DM_BACKEND_AUTO && !dm_rank(d))
            || d->family == UINT32_MAX || d->api < VK_API_VERSION_1_1) continue;
        if (!dm_init_device(&s->vk, d)) {
            dm_release_device(&s->vk, d);
            continue;
        }
        s->d = d;
        break;
    }
    DmDevice *d = s->d;
    if (!d) goto fail;
    s->fill = (PFN_vkCmdFillBuffer)s->vk.GetDeviceProcAddr(d->device, "vkCmdFillBuffer");
    if (!s->fill) goto fail;
    PFN_vkGetInstanceProcAddr get = (PFN_vkGetInstanceProcAddr)dm_symbol(s->vk.library, "vkGetInstanceProcAddr");
    PFN_vkGetPhysicalDeviceProperties2 props =
        (PFN_vkGetPhysicalDeviceProperties2)get(s->vk.instance, "vkGetPhysicalDeviceProperties2");
    if (props) {
        VkPhysicalDeviceSubgroupProperties subgroup = { .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_PROPERTIES };
        VkPhysicalDeviceProperties2 info = {
            .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2, .pNext = &subgroup
        };
        props(d->physical, &info);
        if ((subgroup.supportedStages & VK_SHADER_STAGE_COMPUTE_BIT) && subgroup.subgroupSize) {
            s->features = subgroup.supportedOperations;
            s->width = subgroup.subgroupSize;
        }
    }
    VkPushConstantRange push = { .stageFlags = VK_SHADER_STAGE_COMPUTE_BIT, .size = 128 };
    VkPipelineLayoutCreateInfo layout = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO, .setLayoutCount = 1,
        .pSetLayouts = &d->descriptors, .pushConstantRangeCount = 1, .pPushConstantRanges = &push
    };
    VkDescriptorPoolSize size = { VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, frames * DG_PASSES * 4 };
    VkDescriptorPoolCreateInfo pool = {
        .sType = VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO, .maxSets = frames * DG_PASSES,
        .poolSizeCount = 1, .pPoolSizes = &size
    };
    if (d->CreatePipelineLayout(d->device, &layout, NULL, &s->layout) != VK_SUCCESS
        || d->CreateDescriptorPool(d->device, &pool, NULL, &s->descriptors) != VK_SUCCESS) goto fail;
    s->frame_count = frames;
    s->stage_words = words;
    for (uint32_t i = 0; i < frames; ++i) if (!dg_frame_init(s, &s->frames[i])) goto fail;
    return s;
fail:
    dlm_gpu_close(s);
    return NULL;
}

uint32_t dlm_gpu_width(void *handle) {
    DgStream *s = handle;
    return s ? s->width : 0;
}

bool dlm_gpu_supports(void *handle, uint32_t mode) {
    DgStream *s = handle;
    if (!s || mode < DG_MASK || mode > DG_COMPACT) return false;
    uint32_t required = VK_SUBGROUP_FEATURE_BASIC_BIT |
        (mode == DG_MASK ? VK_SUBGROUP_FEATURE_BALLOT_BIT : VK_SUBGROUP_FEATURE_ARITHMETIC_BIT);
    if (mode == DG_SCAN || mode == DG_COMPACT) required |= VK_SUBGROUP_FEATURE_SHUFFLE_BIT;
    return (s->features & required) == required;
}

/* Unsafe boundary: module is a spirv-val checked dlm build artifact with
 * matching ABI, descriptor count and mode. Copy to aligned pCode storage. */
uint32_t dlm_gpu_kernel(void *handle, uint8_t *bytes, size_t n, uint32_t mode,
                        uint32_t inputs, uint32_t params, bool subgroup) {
    DgStream *s = handle;
    if (!s || s->failed || s->record || !bytes || n < 20 || n % 4 || mode > DG_COMPACT
        || inputs > 3 || (mode == DG_COMPACT && inputs > 2) || params > 31
        || (subgroup && !dlm_gpu_supports(s, mode)) || s->program_count == DG_PROGRAMS) return 0;
    uint32_t *code = malloc(n);
    if (!code) return 0;
    memcpy(code, bytes, n);
    DmDevice *d = s->d;
    VkShaderModuleCreateInfo ci = {
        .sType = VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO, .codeSize = n, .pCode = code
    };
    VkShaderModule module;
    bool ok = code[0] == 0x07230203u && d->CreateShaderModule(d->device, &ci, NULL, &module) == VK_SUCCESS;
    free(code);
    if (!ok) return 0;
    VkComputePipelineCreateInfo info = {
        .sType = VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO, .layout = s->layout,
        .stage = { .sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
                   .stage = VK_SHADER_STAGE_COMPUTE_BIT, .module = module, .pName = "main" }
    };
    DgProgram *p = &s->programs[s->program_count];
    VkResult result = d->CreateComputePipelines(d->device, d->cache, 1, &info, NULL, &p->pipeline);
    d->DestroyShaderModule(d->device, module, NULL);
    if (result != VK_SUCCESS) return 0;
    p->mode = mode;
    p->inputs = inputs;
    p->params = params;
    return ++s->program_count;
}

static DgFrame *dg_ticket(DgStream *s, uint64_t ticket) {
    if (!s || !ticket) return NULL;
    for (uint32_t i = 0; i < s->frame_count; ++i)
        if (s->frames[i].ticket == ticket && !s->frames[i].dropped) return &s->frames[i];
    return NULL;
}

static bool dg_wait(DgStream *s, DgFrame *f, uint64_t ns) {
    if (f->complete) return true;
    DmDevice *d = s->d;
    VkResult r = d->WaitForFences(d->device, 1, &f->fence, VK_TRUE, ns);
    if (r == VK_TIMEOUT) return false;
    if (r != VK_SUCCESS || (!f->dropped && f->down && !dm_host_sync(d, &f->download, f->down * 4, true))) {
        s->failed = true;
        return false;
    }
    for (uint32_t i = 0; i < DG_SLOTS; ++i) if (s->slots[i].last == f) s->slots[i].last = NULL;
    for (uint32_t i = 0; i < f->garbage; ++i) dm_free_allocation(d, &f->retired[i]);
    f->garbage = 0;
    f->complete = true;
    return true;
}

bool dlm_gpu_wait(void *handle, uint64_t ticket, uint64_t ns) {
    DgFrame *f = dg_ticket(handle, ticket);
    return f && dg_wait(handle, f, ns);
}

bool dlm_gpu_discard(void *handle, uint64_t ticket) {
    DgFrame *f = dg_ticket(handle, ticket);
    if (!f) return false;
    f->dropped = true;
    if (dg_wait(handle, f, 0)) f->ticket = 0;
    return true;
}

/* A replaced slot is immutable until its last submission completes. There
 * can be at most one retired allocation per slot and ticket. */
bool dlm_gpu_resize(void *handle, uint32_t slot, uint32_t words) {
    DgStream *s = handle;
    if (!s || s->failed || s->record || slot >= DG_SLOTS
        || words > s->d->properties.limits.maxStorageBufferRange / 4) return false;
    DgSlot *b = &s->slots[slot];
    if (words && words <= b->capacity) return true;
    DmAllocation next = {0};
    VkBufferUsageFlags usage = VK_BUFFER_USAGE_STORAGE_BUFFER_BIT | VK_BUFFER_USAGE_INDIRECT_BUFFER_BIT
        | VK_BUFFER_USAGE_TRANSFER_SRC_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT;
    if (words && !dm_alloc_buffer(s->d, &next, words * 4, usage, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT, false)
        && !dm_alloc_buffer(s->d, &next, words * 4, usage, 0, false)) return false;
    if (b->last) {
        DgFrame *f = b->last;
        f->retired[f->garbage++] = b->data;
    } else dm_free_allocation(s->d, &b->data);
    *b = (DgSlot){ .data = next, .capacity = words };
    s->used[slot] = 0;
    return true;
}

/* Zero is unavailable, one CPU, two Vulkan. Honor the math backend even
 * before any calibration data exists. Never block to obtain a free frame. */
uint32_t dlm_gpu_route(void *handle, bool measured, uint32_t n) {
    DgStream *s = handle;
    DmBackend backend = dm_backend();
    if (backend == DM_BACKEND_CPU) return 1;
    bool forced = dm_forced(backend);
    if (s && !s->failed && !s->record && s->serial < UINT64_MAX && n <= 4096
        && (backend != DM_BACKEND_HARDWARE || dm_rank(s->d) >= 3)
        && (forced || (measured && dm_rank(s->d)))) {
        for (uint32_t i = 0; i < s->frame_count; ++i) {
            DgFrame *f = &s->frames[i];
            if (!f->ticket || (f->dropped && dg_wait(s, f, 0))) return 2;
            if (s->failed) break;
        }
    }
    return forced ? 0 : 1;
}

uint32_t dlm_gpu_pending(void *handle) {
    DgStream *s = handle;
    uint32_t pending = 0;
    if (s) for (uint32_t i = 0; i < s->frame_count; ++i) {
        DgFrame *f = &s->frames[i];
        if (f->ticket && !dg_wait(s, f, 0)) ++pending;
    }
    return pending;
}

bool dlm_gpu_begin(void *handle) {
    DgStream *s = handle;
    if (!s || s->failed || s->record || s->serial == UINT64_MAX) return false;
    DgFrame *f = NULL;
    for (uint32_t i = 0; i < s->frame_count; ++i) {
        DgFrame *candidate = &s->frames[i];
        if (candidate->ticket && candidate->dropped && dg_wait(s, candidate, 0)) candidate->ticket = 0;
        if (!candidate->ticket && !f) f = candidate;
    }
    if (!f || s->failed) return false;
    DmDevice *d = s->d;
    VkCommandBufferBeginInfo begin = {
        .sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO, .flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT
    };
    if (d->ResetCommandPool(d->device, f->pool, 0) != VK_SUCCESS
        || d->BeginCommandBuffer(f->command, &begin) != VK_SUCCESS) return false;
    d->command = f->command;
    s->record = f;
    f->up = f->down = f->passes = 0;
    memcpy(s->pending, s->used, sizeof(s->used));
    s->touched = 0;
    s->reads = s->writes = s->serial ? UINT32_MAX : 0;
    return true;
}

bool dlm_gpu_cancel(void *handle) {
    DgStream *s = handle;
    if (!s || !s->record) return false;
    s->record = NULL;
    return true;
}

#define DG_STAGE (VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT | VK_PIPELINE_STAGE_TRANSFER_BIT)
#define DG_WRITE (VK_ACCESS_SHADER_WRITE_BIT | VK_ACCESS_TRANSFER_WRITE_BIT)
#define DG_READ (VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_TRANSFER_READ_BIT)

/* Disjoint transfers and kernels need no intervening queue barrier. */
static void dg_access(DgStream *s, uint32_t reads, uint32_t writes) {
    if ((s->writes & (reads | writes)) || (s->reads & writes)) {
        dm_barrier(s->d, DG_STAGE, DG_WRITE, DG_STAGE, DG_READ | DG_WRITE);
        s->reads = s->writes = 0;
    }
    s->reads |= reads;
    s->writes |= writes;
    s->touched |= reads | writes;
}

bool dlm_gpu_upload(void *handle, uint32_t slot, uint32_t *data, size_t n) {
    DgStream *s = handle;
    if (!s || !s->record || slot >= DG_SLOTS || n > s->slots[slot].capacity
        || n > s->stage_words - s->record->up || (n && !data)) return false;
    DgFrame *f = s->record;
    if (n) {
        memcpy((uint32_t *)f->upload.mapped + f->up, data, n * 4);
        VkBufferCopy region = { .srcOffset = f->up * 4, .size = n * 4 };
        dg_access(s, 0, 1u << slot);
        s->d->CmdCopyBuffer(f->command, f->upload.buffer, s->slots[slot].data.buffer, 1, &region);
        f->up += (uint32_t)n;
    }
    s->pending[slot] = (uint32_t)n;
    return true;
}

bool dlm_gpu_copy(void *handle, uint32_t src, uint32_t first, uint32_t dst, uint32_t at, uint32_t n) {
    DgStream *s = handle;
    if (!s || !s->record || src >= DG_SLOTS || dst >= DG_SLOTS || src == dst
        || first > s->pending[src] || n > s->pending[src] - first
        || at > s->pending[dst] || n > s->slots[dst].capacity - at) return false;
    if (!n) return true;
    VkBufferCopy region = { .srcOffset = first * 4, .dstOffset = at * 4, .size = n * 4 };
    dg_access(s, 1u << src, 1u << dst);
    s->d->CmdCopyBuffer(s->d->command, s->slots[src].data.buffer, s->slots[dst].data.buffer, 1, &region);
    if (s->pending[dst] < at + n) s->pending[dst] = at + n;
    return true;
}

bool dlm_gpu_download(void *handle, uint32_t slot, uint32_t start, uint32_t count) {
    DgStream *s = handle;
    if (!s || !s->record || slot >= DG_SLOTS || start > s->pending[slot]
        || count > s->pending[slot] - start || count > s->stage_words - s->record->down) return false;
    if (!count) return true;
    DgFrame *f = s->record;
    VkBufferCopy region = { .srcOffset = start * 4, .dstOffset = f->down * 4, .size = count * 4 };
    dg_access(s, 1u << slot, 0);
    s->d->CmdCopyBuffer(f->command, s->slots[slot].data.buffer, f->download.buffer, 1, &region);
    f->down += count;
    return true;
}

bool dlm_gpu_read(void *handle, uint64_t ticket, uint32_t start, uint32_t *out, size_t n) {
    DgFrame *f = dg_ticket(handle, ticket);
    if (!f || start > f->down || n > f->down - start || (n && !out) || !dg_wait(handle, f, 0)) return false;
    if (n) memcpy(out, (uint32_t *)f->download.mapped + start, n * 4);
    return true;
}

bool dlm_gpu_dispatch(void *handle, uint32_t kernel, uint32_t n, uint32_t *src, size_t inputs,
                      uint32_t dst, uint32_t *args, size_t params) {
    DgStream *s = handle;
    if (!s || !s->record || !kernel || kernel > s->program_count || dst >= DG_SLOTS
        || (inputs && !src) || (params && !args)) return false;
    DgProgram *p = &s->programs[kernel - 1];
    bool compact = p->mode == DG_COMPACT;
    if (params != p->params || inputs != p->inputs + compact || (compact && n > 4096)) return false;
    uint32_t groups = n / 64 + (n % 64 != 0);
    DmDevice *d = s->d;
    if (groups > d->properties.limits.maxComputeWorkGroupCount[0]) return false;
    uint64_t required = p->mode == DG_MASK ? n / 32 + (n % 32 != 0)
        : p->mode == DG_REDUCE ? groups : p->mode == DG_SCAN ? (uint64_t)n + groups : n;
    if (required > s->slots[dst].capacity) return false;
    uint32_t reads = 0, writes = 1u << dst;
    for (uint32_t i = 0; i < inputs; ++i) {
        if (src[i] >= DG_SLOTS || src[i] == dst
            || s->pending[src[i]] < (i == p->inputs && n ? groups + 1 : n)) return false;
        reads |= 1u << src[i];
    }
    if (!n) { s->pending[dst] = 0; return true; }
    DgFrame *f = s->record;
    if (f->passes == DG_PASSES) return false;
    VkDescriptorSet set = f->sets[f->passes++];
    VkDescriptorBufferInfo info[4];
    VkWriteDescriptorSet descriptors[4];
    for (uint32_t i = 0; i <= inputs; ++i) {
        uint32_t slot = i == p->inputs ? dst : src[i < p->inputs ? i : i - 1];
        uint32_t words = slot == dst ? (uint32_t)required : s->pending[slot];
        info[i] = (VkDescriptorBufferInfo){ .buffer = s->slots[slot].data.buffer, .range = words * 4 };
        descriptors[i] = (VkWriteDescriptorSet){
            .sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, .dstSet = set, .dstBinding = i,
            .descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, .descriptorCount = 1, .pBufferInfo = &info[i]
        };
    }
    d->UpdateDescriptorSets(d->device, (uint32_t)inputs + 1, descriptors, 0, NULL);
    /* Compact writes only a prefix. Never expose uninitialized device memory
     * if the caller requests the entire capacity, even on rejected offsets. */
    if (compact) {
        dg_access(s, 0, writes);
        s->fill(f->command, s->slots[dst].data.buffer, 0, n * 4, 0);
    }
    dg_access(s, reads, writes);
    uint32_t push[32] = { n };
    if (params) memcpy(push + 1, args, params * 4);
    d->CmdBindPipeline(f->command, VK_PIPELINE_BIND_POINT_COMPUTE, p->pipeline);
    d->CmdBindDescriptorSets(f->command, VK_PIPELINE_BIND_POINT_COMPUTE, s->layout, 0, 1, &set, 0, NULL);
    d->CmdPushConstants(f->command, s->layout, VK_SHADER_STAGE_COMPUTE_BIT, 0, (uint32_t)(params + 1) * 4, push);
    d->CmdDispatch(f->command, groups, 1, 1);
    s->pending[dst] = (uint32_t)required;
    return true;
}

uint64_t dlm_gpu_submit(void *handle) {
    DgStream *s = handle;
    if (!s || !s->record || s->failed) return 0;
    DmDevice *d = s->d;
    DgFrame *f = s->record;
    s->record = NULL;
    if (f->down) dm_barrier(d, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_ACCESS_TRANSFER_WRITE_BIT,
                            VK_PIPELINE_STAGE_HOST_BIT, VK_ACCESS_HOST_READ_BIT);
    if ((f->up && !dm_host_sync(d, &f->upload, f->up * 4, false))
        || d->EndCommandBuffer(f->command) != VK_SUCCESS
        || d->ResetFences(d->device, 1, &f->fence) != VK_SUCCESS) return 0;
    VkSubmitInfo submit = {
        .sType = VK_STRUCTURE_TYPE_SUBMIT_INFO, .commandBufferCount = 1, .pCommandBuffers = &f->command
    };
    if (d->QueueSubmit(d->queue, 1, &submit, f->fence) != VK_SUCCESS) {
        s->failed = true;
        return 0;
    }
    memcpy(s->used, s->pending, sizeof(s->used));
    for (uint32_t i = 0; i < DG_SLOTS; ++i) if (s->touched & (1u << i)) s->slots[i].last = f;
    f->complete = f->dropped = false;
    f->ticket = ++s->serial;
    return f->ticket;
}
#undef DG_STAGE
#undef DG_WRITE
#undef DG_READ
#endif
