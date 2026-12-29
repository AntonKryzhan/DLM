// Standalone Vulkan 1.1 oracle. Run at the repository root with dlm,
// glslangValidator and spirv-val on PATH and Vulkan development headers.
//   for mode in map mask subgroup reduce subgroup-reduce scan subgroup-scan compact subgroup-compact; do
//     kernel=batch_match_flags
//     case "$mode" in *scan) kernel=batch_read_u32 ;; esac
//     dlm build lib/std/batch.dlm --spirv-kernel "$kernel" --spirv-mode "$mode" -o "$mode.spv" || exit 1
//   done
//   for mode in compact subgroup-compact; do
//     dlm build lib/std/batch.dlm --spirv-kernel batch_match_flags --spirv-mode "$mode" --spirv-scatter batch_index_offset -o "$mode-map.spv" || exit 1
//   done
//   cc -std=c11 -O2 tools/test_batch_vulkan.c -lvulkan -o test_batch_vulkan
//   ./test_batch_vulkan
// Optional comparison against an external, unmodified AKEngine shader:
//   glslangValidator -V --target-env vulkan1.1 "$AK_ROOT/assets/shaders/ak_visibility.comp" -o ak_visibility.spv
//   spirv-val --target-env vulkan1.1 ak_visibility.spv && ./test_batch_vulkan ak_visibility.spv
// Standalone AKEngine graph check, independent of the DLM map test artifacts:
//   glslangValidator -V --target-env vulkan1.1 tools/test_batch_indirect.vert -o indirect.spv
//   ./test_batch_vulkan --frame baseline.spv candidate.spv indirect.spv
//   ./test_batch_vulkan --frame-emit baseline.spv emit_only.spv indirect.spv [subgroup.spv]
#include <vulkan/vulkan.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define COUNT(a) (sizeof(a) / sizeof((a)[0]))
#define TYPE(t) .sType = VK_STRUCTURE_TYPE_##t
#define VK(call) do { \
    VkResult status_ = (call); \
    if (status_ != VK_SUCCESS) { \
        fprintf(stderr, "%s:%d %s failed (%d)\n", __FILE__, __LINE__, #call, status_); \
        exit(2); \
    } \
} while (0)

enum { CAP = 4224, BYTES = CAP * sizeof(uint32_t) };
typedef struct {
    VkBuffer buffer;
    VkDeviceMemory memory;
    uint32_t *mapped;
} Storage;

static VkPhysicalDevice physical;
static VkDevice device;
static VkQueue queue;
static VkDescriptorSet descriptor;
static VkPipelineLayout layout;
static VkCommandBuffer cmd;
static VkFence fence;
static Storage flags, result, offsets;

static void require(bool ok, const char *why) {
    if (!ok) {
        fprintf(stderr, "%s\n", why);
        exit(2);
    }
}

static uint32_t select_queue(VkInstance instance, bool frame) {
    uint32_t n = 0;
    VK(vkEnumeratePhysicalDevices(instance, &n, NULL));
    require(n != 0, "No Vulkan devices found");
    VkPhysicalDevice *devices = calloc(n, sizeof(*devices));
    require(devices != NULL, "Cannot allocate device list");
    VK(vkEnumeratePhysicalDevices(instance, &n, devices));
    for (uint32_t i = 0; i < n; ++i) {
        VkPhysicalDeviceProperties props;
        vkGetPhysicalDeviceProperties(devices[i], &props);
        if (props.apiVersion < VK_API_VERSION_1_1) continue;
        if (frame) {
            VkPhysicalDeviceFeatures features;
            vkGetPhysicalDeviceFeatures(devices[i], &features);
            if (!features.drawIndirectFirstInstance || !features.vertexPipelineStoresAndAtomics) continue;
        }
        uint32_t count = 0;
        vkGetPhysicalDeviceQueueFamilyProperties(devices[i], &count, NULL);
        VkQueueFamilyProperties *families = calloc(count, sizeof(*families));
        require(families != NULL, "Cannot allocate queue list");
        vkGetPhysicalDeviceQueueFamilyProperties(devices[i], &count, families);
        for (uint32_t j = 0; j < count; ++j) {
            if (!(families[j].queueFlags & VK_QUEUE_COMPUTE_BIT)) continue;
            if (frame && !(families[j].queueFlags & VK_QUEUE_GRAPHICS_BIT)) continue;
            physical = devices[i];
            free(families);
            free(devices);
            return j;
        }
        free(families);
    }
    free(devices);
    fprintf(stderr, "No Vulkan 1.1 %s queue\n", frame ?
            "graphics+compute with indirect first instance and vertex atomics" : "compute");
    exit(2);
}

static Storage make_storage(VkDeviceSize bytes, VkBufferUsageFlags usage) {
    Storage b = {0};
    VkBufferCreateInfo ci = {
        TYPE(BUFFER_CREATE_INFO), .size = bytes, .usage = usage
    };
    VK(vkCreateBuffer(device, &ci, NULL, &b.buffer));
    VkMemoryRequirements req;
    vkGetBufferMemoryRequirements(device, b.buffer, &req);
    VkPhysicalDeviceMemoryProperties p;
    vkGetPhysicalDeviceMemoryProperties(physical, &p);
    VkMemoryPropertyFlags wanted = VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT;
    uint32_t i = 0;
    while (i < p.memoryTypeCount && (!(req.memoryTypeBits & (1u << i)) ||
           (p.memoryTypes[i].propertyFlags & wanted) != wanted)) ++i;
    require(i < p.memoryTypeCount, "No coherent host-visible storage buffer memory");
    VkMemoryAllocateInfo ai = {
        TYPE(MEMORY_ALLOCATE_INFO), .allocationSize = req.size, .memoryTypeIndex = i
    };
    VK(vkAllocateMemory(device, &ai, NULL, &b.memory));
    VK(vkBindBufferMemory(device, b.buffer, b.memory, 0));
    void *ptr = NULL;
    VK(vkMapMemory(device, b.memory, 0, bytes, 0, &ptr));
    b.mapped = ptr;
    return b;
}

static Storage storage(VkDeviceSize bytes) {
    return make_storage(bytes, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT);
}

static void release(Storage b) {
    vkUnmapMemory(device, b.memory);
    vkDestroyBuffer(device, b.buffer, NULL);
    vkFreeMemory(device, b.memory, NULL);
}

static VkShaderModule shader_module(const char *path) {
    FILE *file = fopen(path, "rb");
    if (!file) {
        perror(path);
        exit(2);
    }
    require(fseek(file, 0, SEEK_END) == 0, "Cannot seek SPIR-V");
    long length = ftell(file);
    require(length >= 20 && length % 4 == 0, "Invalid SPIR-V length");
    rewind(file);
    uint32_t *words = malloc((size_t)length);
    require(words && fread(words, 1, (size_t)length, file) == (size_t)length, "Cannot read SPIR-V");
    fclose(file);
    VkShaderModuleCreateInfo ci = {
        TYPE(SHADER_MODULE_CREATE_INFO), .codeSize = (size_t)length, .pCode = words
    };
    VkShaderModule module;
    VK(vkCreateShaderModule(device, &ci, NULL, &module));
    free(words);
    return module;
}

static VkPipeline pipeline(const char *path) {
    VkShaderModule module = shader_module(path);
    VkComputePipelineCreateInfo pc = {
        TYPE(COMPUTE_PIPELINE_CREATE_INFO), .layout = layout,
        .stage = {TYPE(PIPELINE_SHADER_STAGE_CREATE_INFO), .stage = VK_SHADER_STAGE_COMPUTE_BIT,
                  .module = module, .pName = "main"}
    };
    VkPipeline pipe;
    VK(vkCreateComputePipelines(device, VK_NULL_HANDLE, 1, &pc, NULL, &pipe));
    vkDestroyShaderModule(device, module, NULL);
    return pipe;
}

static void begin_commands(void) {
    VK(vkResetCommandBuffer(cmd, 0));
    VkCommandBufferBeginInfo bi = {
        TYPE(COMMAND_BUFFER_BEGIN_INFO), .flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT
    };
    VK(vkBeginCommandBuffer(cmd, &bi));
}

static void finish_commands(VkPipelineStageFlags stages) {
    VkMemoryBarrier after = {
        TYPE(MEMORY_BARRIER), .srcAccessMask = VK_ACCESS_SHADER_WRITE_BIT,
        .dstAccessMask = VK_ACCESS_HOST_READ_BIT
    };
    vkCmdPipelineBarrier(cmd, stages, VK_PIPELINE_STAGE_HOST_BIT, 0, 1, &after, 0, NULL, 0, NULL);
    VK(vkEndCommandBuffer(cmd));
    VkSubmitInfo submit = {TYPE(SUBMIT_INFO), .commandBufferCount = 1, .pCommandBuffers = &cmd};
    VK(vkResetFences(device, 1, &fence));
    VK(vkQueueSubmit(queue, 1, &submit, fence));
    VK(vkWaitForFences(device, 1, &fence, VK_TRUE, stages == VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT ?
                       10000000000ull : 180000000000ull));
}

static void submit(VkPipeline pipe, const uint32_t *args, uint32_t x, uint32_t y, uint32_t z) {
    begin_commands();
    VkMemoryBarrier before = {
        TYPE(MEMORY_BARRIER), .srcAccessMask = VK_ACCESS_HOST_WRITE_BIT,
        .dstAccessMask = VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_SHADER_WRITE_BIT
    };
    vkCmdPipelineBarrier(cmd, VK_PIPELINE_STAGE_HOST_BIT, VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                         0, 1, &before, 0, NULL, 0, NULL);
    vkCmdBindPipeline(cmd, VK_PIPELINE_BIND_POINT_COMPUTE, pipe);
    vkCmdBindDescriptorSets(cmd, VK_PIPELINE_BIND_POINT_COMPUTE, layout, 0, 1, &descriptor, 0, NULL);
    vkCmdPushConstants(cmd, layout, VK_SHADER_STAGE_COMPUTE_BIT, 0, 5 * sizeof(uint32_t), args);
    vkCmdDispatch(cmd, x, y, z);
    finish_commands(VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT);
}

static void dispatch(VkPipeline pipe, const uint32_t *args, uint32_t src, uint32_t dst,
                     uint32_t bases, uint32_t x, uint32_t y, uint32_t z) {
    VkDescriptorBufferInfo buffers[] = {
        {flags.buffer, 0, src * sizeof(uint32_t)}, {result.buffer, 0, dst * sizeof(uint32_t)},
        {offsets.buffer, 0, bases * sizeof(uint32_t)}
    };
    VkWriteDescriptorSet writes[COUNT(buffers)];
    for (unsigned i = 0; i < COUNT(writes); ++i) {
        writes[i] = (VkWriteDescriptorSet){
            TYPE(WRITE_DESCRIPTOR_SET), .dstSet = descriptor, .dstBinding = i, .descriptorCount = 1,
            .descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, .pBufferInfo = &buffers[i]
        };
    }
    vkUpdateDescriptorSets(device, COUNT(writes), writes, 0, NULL);
    submit(pipe, args, x, y, z);
}

enum Shape { NORMAL, EXACT, EXTRA_GROUP, SHORT_SRC, SHORT_DST, BAD_Y, BAD_Z,
             SHORT_BASE, BAD_START, WRAP_BASE, OVERLAP, WRONG_TOTAL };
enum Mode { MAP, MASK, REDUCE, SCAN, COMPACT, PROJECT };

static void check(const char *file, VkPipeline pipe, enum Mode mode, uint32_t n,
                  uint32_t required, uint32_t excluded, enum Shape shape) {
    uint32_t input[CAP], expected[CAP], prefix[CAP];
    uint32_t base = required & 1u ? 0xfffffff3u : 17u;
    uint32_t stride = excluded & 2u ? 37u : 16u;
    uint32_t args[] = {n, required, excluded, base, stride};
    bool compact = mode == COMPACT || mode == PROJECT;
    uint32_t blocks = (n + 63) / 64;
    uint32_t words = mode == MASK ? (n + 31) / 32 : mode == REDUCE ? blocks :
                     mode == SCAN ? n + blocks : n;
    uint32_t bases = shape == SHORT_BASE ? blocks : blocks + 1;
    uint32_t src = shape == EXACT ? n : shape == SHORT_SRC ? n - 1 : CAP;
    uint32_t dst = shape == EXACT ? words : shape == SHORT_DST ? words - 1 : CAP;
    // Dispatch one workgroup even for zero count to exercise the shader guard.
    uint32_t groups = n ? blocks : 1;
    bool valid = src >= n && dst >= words && shape != BAD_Y && shape != BAD_Z;
    if (compact && (blocks > 64 || shape >= SHORT_BASE)) valid = false;
    require(words <= CAP && n <= CAP && src && dst && src <= CAP && dst <= CAP, "Invalid test range");
    uint32_t state = 0x72652ab1u ^ (n << 8) ^ required ^ excluded;
    for (unsigned i = 0; i < CAP; ++i) {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        input[i] = flags.mapped[i] = state;
        result.mapped[i] = 0xcc3369a5u ^ i;
        prefix[i] = 0;
        expected[i] = valid && !compact && i < words ? 0 : result.mapped[i];
    }
    uint32_t kept = 0;
    for (unsigned i = 0; i < n; ++i) {
        uint32_t bit = (input[i] & required) == required && !(input[i] & excluded);
        if (valid) {
            switch (mode) {
            case MAP: expected[i] = bit; break;
            case MASK: expected[i / 32] |= bit << (i % 32); break;
            case REDUCE: expected[i / 64] += bit; break;
            case SCAN:
                // The identity kernel receives random words, including wraparound.
                expected[i] = expected[n + i / 64];
                expected[n + i / 64] += input[i];
                break;
            case COMPACT:
            case PROJECT:
                if (bit) expected[kept] = mode == COMPACT ? i : base + i * stride;
                break;
            }
        }
        kept += bit;
        prefix[1 + i / 64] = kept;
    }
    if (shape == BAD_START) prefix[0] = 1;
    if (shape == WRAP_BASE) prefix[blocks] = UINT32_MAX;
    if (shape == OVERLAP) prefix[2] = 0;
    if (shape == WRONG_TOTAL) prefix[1] = 1;
    memcpy(offsets.mapped, prefix, BYTES);
    dispatch(pipe, args, src, dst, bases, groups + (shape == EXTRA_GROUP),
             1 + (shape == BAD_Y), 1 + (shape == BAD_Z));
    require(!memcmp(input, flags.mapped, BYTES), "Shader modified its input");
    require(!memcmp(prefix, offsets.mapped, BYTES), "Shader modified its bases");
    for (unsigned i = 0; i < CAP; ++i) {
        if (result.mapped[i] == expected[i]) continue;
        fprintf(stderr, "%s n=%u shape=%d required=%08x excluded=%08x word %u expected=%08x got=%08x\n",
                file, n, shape, required, excluded, i, expected[i], result.mapped[i]);
        exit(1);
    }
}

static void run(const char *file, enum Mode mode) {
    VkPipeline pipe = pipeline(file);
    const uint32_t counts[] = {1, 31, 32, 33, 63, 64, 65, 2047, 2048, 2049, 4095, 4096, 4097};
    const uint32_t filters[][2] = {
        {0, 0}, {0x11, 0x40}, {1, 1}, {0, 0x80000000u}, {0x80000000u, 0x20}, {7, 0x18}, {1, 0}
    };
    const enum Shape shapes[] = {EXACT, EXTRA_GROUP, SHORT_SRC, SHORT_DST, BAD_Y, BAD_Z};
    for (size_t j = 0; j < COUNT(counts); ++j)
        for (size_t k = 0; k < COUNT(filters); ++k)
            check(file, pipe, mode, counts[j], filters[k][0], filters[k][1], NORMAL);
    check(file, pipe, mode, 0, 0, 0, NORMAL);
    for (size_t j = 0; j < COUNT(shapes); ++j)
        check(file, pipe, mode, 65, 1, 2, shapes[j]);
    size_t cases = COUNT(counts) * COUNT(filters) + 1 + COUNT(shapes);
    if (mode == COMPACT || mode == PROJECT) {
        check(file, pipe, mode, 129, 1, 2, SHORT_BASE);
        check(file, pipe, mode, 129, 1, 2, BAD_START);
        check(file, pipe, mode, 129, 1, 2, WRAP_BASE);
        check(file, pipe, mode, 256, 1, 2, OVERLAP);
        check(file, pipe, mode, 64, 0, 0, WRONG_TOTAL);
        cases += 5;
    }
    printf("%s PASS %zu dispatches, input and guard tails unchanged\n",
           file, cases);
    vkDestroyPipeline(device, pipe, NULL);
}

// One AK phase-3 non-cluster job. The two paths share only immutable inputs
// (CPU LOD choices and command template). No CPU counts or prefix sums.
static void compare_visibility(const char *path, bool use_subgroups) {
    enum { HEADER = 16, JOBS = 6400, FIRST = 1, CMD = JOBS + 40,
           CHOICES = CMD + 8, MAX_DRAW = 2048, LIST = CHOICES + MAX_DRAW,
           OBJECTS = LIST + MAX_DRAW + 16, WORDS = HEADER + OBJECTS + MAX_DRAW * 16 };
    Storage scene = storage(WORDS * sizeof(uint32_t));
    VkDescriptorBufferInfo info = {scene.buffer, 0, VK_WHOLE_SIZE};
    VkWriteDescriptorSet write = {
        TYPE(WRITE_DESCRIPTOR_SET), .dstSet = descriptor, .dstBinding = 4, .descriptorCount = 1,
        .descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, .pBufferInfo = &info
    };
    vkUpdateDescriptorSets(device, 1, &write, 0, NULL);
    VkPipeline ak = pipeline(path);
    VkPipeline reduce = pipeline(use_subgroups ? "subgroup-reduce.spv" : "reduce.spv");
    VkPipeline scan = pipeline(use_subgroups ? "subgroup-scan.spv" : "scan.spv");
    VkPipeline scatter = pipeline(use_subgroups ? "subgroup-compact-map.spv" : "compact-map.spv");
    const uint32_t counts[] = {1, 2, 31, 32, 33, 63, 64, 65, 127, 129, 2047, MAX_DRAW};
    const uint32_t work[] = {3, FIRST, 1920, 1080, 0};
    const uint32_t guard = 0xdec0de01u;
    uint32_t *packet = scene.mapped + HEADER;
    memset(scene.mapped, 0, WORDS * sizeof(uint32_t));
    scene.mapped[1] = HEADER;
    packet[4] = packet[5] = 0x3f800000u;
    packet[3114] = JOBS;
    uint32_t choices[MAX_DRAW];
    unsigned cases = 0;
    for (size_t j = 0; j < COUNT(counts); ++j) {
        uint32_t n = counts[j], groups = (n + 63u) / 64u;
        for (uint32_t pattern = 0; pattern < 4; ++pattern) {
            uint32_t lod = (pattern + n) % 3u;
            for (uint32_t i = 0; i < n; ++i) {
                uint32_t h = (i + n) * 2654435761u;
                choices[i] = pattern == 0 ? lod : pattern == 1 ? 4u :
                             pattern == 2 ? h >> 29 : (i % 32u == 31u || i + 1 == n ? lod : 3u);
            }
            // Required=lod, excluded=~lod selects exactly the chosen level.
            uint32_t args[] = {n, lod, ~lod, OBJECTS, 16};
            uint32_t scan_args[] = {groups, 0, 0, 0, 0};
            memcpy(flags.mapped, choices, n * sizeof(uint32_t));
            dispatch(reduce, args, n, groups, 1, groups, 1, 1);
            memcpy(flags.mapped, result.mapped, groups * sizeof(uint32_t));
            dispatch(scan, scan_args, groups, groups + 1, 1, 1, 1, 1);
            memcpy(offsets.mapped, result.mapped, (groups + 1) * sizeof(uint32_t));
            uint32_t kept = offsets.mapped[groups];
            require(kept <= n, "DLM draw count exceeds input");
            memcpy(flags.mapped, choices, n * sizeof(uint32_t));
            for (unsigned i = 0; i <= n; ++i) result.mapped[i] = guard;
            dispatch(scatter, args, n, n, groups + 1, groups, 1, 1);
            uint32_t command[] = {3u * (n + 1), kept, 7u + lod, (uint32_t)-13, 97u + pattern};
            for (uint32_t planes = 0; planes < 2; ++planes) {
                uint32_t job[] = {OBJECTS, n, CHOICES, CMD, LIST, command[4], command[2],
                                  command[0], command[3], lod, 0, planes};
                memcpy(packet + JOBS + FIRST * 20, job, sizeof(job));
                memset(packet + CMD, 0xff, sizeof(command));
                if (!planes) memcpy(packet + CHOICES, choices, n * sizeof(uint32_t));
                else {
                    memset(packet + CHOICES, 0, ((n + 31u) / 32u) * sizeof(uint32_t));
                    for (unsigned i = 0; i < n; ++i)
                        if (choices[i] == lod) packet[CHOICES + i / 32u] |= 1u << (i % 32u);
                }
                for (unsigned i = 0; i <= n; ++i) packet[LIST + i] = guard;
                submit(ak, work, 1, 1, 1);
                if (memcmp(packet + CMD, command, sizeof(command)) ||
                    memcmp(packet + LIST, result.mapped, (n + 1) * sizeof(uint32_t))) {
                    fprintf(stderr, "AK draw mismatch n=%u pattern=%u planes=%u subgroup=%d\n",
                            n, pattern, planes, use_subgroups);
                    exit(1);
                }
                ++cases;
            }
        }
    }
    printf("AK emitDraw %s PASS %u commands, ordered offsets and guard tails\n",
           use_subgroups ? "subgroup" : "shared", cases);
    vkDestroyPipeline(device, scatter, NULL);
    vkDestroyPipeline(device, scan, NULL);
    vkDestroyPipeline(device, reduce, NULL);
    vkDestroyPipeline(device, ak, NULL);
    release(scene);
}

#include "test_ak_frame.h"

int main(int argc, char **argv) {
    bool emit_only = argc >= 2 && strcmp(argv[1], "--frame-emit") == 0;
    bool frame = (argc == 5 || argc == 6) && (emit_only || strcmp(argv[1], "--frame") == 0);
    require(frame || (argc <= 2 && !emit_only && (argc == 1 || strcmp(argv[1], "--frame") != 0)),
            "usage: test_batch_vulkan [ak_visibility.spv | --frame[-emit] baseline.spv candidate.spv indirect.spv [subgroup.spv]]");
    VkApplicationInfo app = {
        TYPE(APPLICATION_INFO), .pApplicationName = "DLM batch oracle", .apiVersion = VK_API_VERSION_1_1
    };
    VkInstanceCreateInfo ic = {TYPE(INSTANCE_CREATE_INFO), .pApplicationInfo = &app};
    VkInstance instance;
    VK(vkCreateInstance(&ic, NULL, &instance));
    uint32_t family = select_queue(instance, frame);
    VkPhysicalDeviceSubgroupProperties subgroup = {TYPE(PHYSICAL_DEVICE_SUBGROUP_PROPERTIES)};
    VkPhysicalDeviceProperties2 props = {TYPE(PHYSICAL_DEVICE_PROPERTIES_2), .pNext = &subgroup};
    vkGetPhysicalDeviceProperties2(physical, &props);
    uint32_t needed = VK_SUBGROUP_FEATURE_BASIC_BIT | VK_SUBGROUP_FEATURE_BALLOT_BIT;
    bool supported = (subgroup.supportedStages & VK_SHADER_STAGE_COMPUTE_BIT) &&
                     (subgroup.supportedOperations & needed) == needed;
    printf("%s subgroupSize=%u stages=%#x operations=%#x\n", props.properties.deviceName,
           subgroup.subgroupSize, subgroup.supportedStages, subgroup.supportedOperations);
    float priority = 1.0f;
    VkDeviceQueueCreateInfo qc = {
        TYPE(DEVICE_QUEUE_CREATE_INFO), .queueFamilyIndex = family,
        .queueCount = 1, .pQueuePriorities = &priority
    };
    VkPhysicalDeviceFeatures enabled = {0};
    if (frame) {
        VkPhysicalDeviceFeatures available;
        vkGetPhysicalDeviceFeatures(physical, &available);
        enabled.drawIndirectFirstInstance = enabled.vertexPipelineStoresAndAtomics = VK_TRUE;
        enabled.multiDrawIndirect = available.multiDrawIndirect;
    }
    VkDeviceCreateInfo dc = {
        TYPE(DEVICE_CREATE_INFO), .pEnabledFeatures = &enabled, .queueCreateInfoCount = 1, .pQueueCreateInfos = &qc
    };
    VK(vkCreateDevice(physical, &dc, NULL, &device));
    vkGetDeviceQueue(device, family, 0, &queue);
    VkCommandPoolCreateInfo cp = {
        TYPE(COMMAND_POOL_CREATE_INFO), .queueFamilyIndex = family,
        .flags = VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT
    };
    VkCommandPool pool;
    VK(vkCreateCommandPool(device, &cp, NULL, &pool));
    VkCommandBufferAllocateInfo ca = {
        TYPE(COMMAND_BUFFER_ALLOCATE_INFO), .commandPool = pool,
        .level = VK_COMMAND_BUFFER_LEVEL_PRIMARY, .commandBufferCount = 1
    };
    VK(vkAllocateCommandBuffers(device, &ca, &cmd));
    VkFenceCreateInfo fi = {TYPE(FENCE_CREATE_INFO)};
    VK(vkCreateFence(device, &fi, NULL, &fence));
    VkDescriptorSetLayoutBinding bindings[4];
    for (unsigned i = 0; i < COUNT(bindings); ++i) {
        bindings[i] = (VkDescriptorSetLayoutBinding){
            .binding = i == 3 ? 4 : i, .descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,
            .descriptorCount = 1, .stageFlags = VK_SHADER_STAGE_COMPUTE_BIT |
                ((frame && i == 3) ? VK_SHADER_STAGE_VERTEX_BIT : 0)
        };
    }
    VkDescriptorSetLayoutCreateInfo ls = {
        TYPE(DESCRIPTOR_SET_LAYOUT_CREATE_INFO), .bindingCount = COUNT(bindings), .pBindings = bindings
    };
    VkDescriptorSetLayout set;
    VK(vkCreateDescriptorSetLayout(device, &ls, NULL, &set));
    VkDescriptorPoolSize size = {.type = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, .descriptorCount = COUNT(bindings)};
    VkDescriptorPoolCreateInfo dp = {
        TYPE(DESCRIPTOR_POOL_CREATE_INFO), .maxSets = 1, .poolSizeCount = 1, .pPoolSizes = &size
    };
    VkDescriptorPool dpool;
    VK(vkCreateDescriptorPool(device, &dp, NULL, &dpool));
    VkDescriptorSetAllocateInfo da = {
        TYPE(DESCRIPTOR_SET_ALLOCATE_INFO), .descriptorPool = dpool,
        .descriptorSetCount = 1, .pSetLayouts = &set
    };
    VK(vkAllocateDescriptorSets(device, &da, &descriptor));
    VkPushConstantRange range = {.stageFlags = VK_SHADER_STAGE_COMPUTE_BIT, .size = 5 * sizeof(uint32_t)};
    VkPipelineLayoutCreateInfo pl = {
        TYPE(PIPELINE_LAYOUT_CREATE_INFO), .setLayoutCount = 1, .pSetLayouts = &set,
        .pushConstantRangeCount = 1, .pPushConstantRanges = &range
    };
    VK(vkCreatePipelineLayout(device, &pl, NULL, &layout));
    if (frame) {
        needed |= VK_SUBGROUP_FEATURE_ARITHMETIC_BIT | VK_SUBGROUP_FEATURE_SHUFFLE_BIT;
        bool optimized = supported && (subgroup.supportedOperations & needed) == needed;
        if (argc == 6 && !optimized) puts("AK subgroup skipped, compute basic+ballot+arithmetic+shuffle required");
        compare_graph(set, argv[2], argv[3], argv[4], emit_only,
                      enabled.multiDrawIndirect ? props.properties.limits.maxDrawIndirectCount : 1,
                      argc == 6 && optimized ? argv[5] : NULL);
    } else {
        flags = storage(BYTES);
        result = storage(BYTES);
        offsets = storage(BYTES);
        run("map.spv", MAP);
        run("mask.spv", MASK);
        if (supported) run("subgroup.spv", MASK);
        else puts("subgroup.spv skipped, compute basic and ballot required");
        run("reduce.spv", REDUCE);
        run("scan.spv", SCAN);
        run("compact.spv", COMPACT);
        run("compact-map.spv", PROJECT);
        if (argc == 2) compare_visibility(argv[1], false);
        needed = VK_SUBGROUP_FEATURE_BASIC_BIT | VK_SUBGROUP_FEATURE_ARITHMETIC_BIT;
        if ((subgroup.supportedStages & VK_SHADER_STAGE_COMPUTE_BIT) &&
            (subgroup.supportedOperations & needed) == needed) {
            run("subgroup-reduce.spv", REDUCE);
            if (subgroup.supportedOperations & VK_SUBGROUP_FEATURE_SHUFFLE_BIT) {
                run("subgroup-scan.spv", SCAN);
                run("subgroup-compact.spv", COMPACT);
                run("subgroup-compact-map.spv", PROJECT);
                if (argc == 2) compare_visibility(argv[1], true);
            } else puts("subgroup scan and compact skipped, shuffle required");
        } else puts("subgroup collectives skipped, compute basic and arithmetic required");
        release(flags);
        release(result);
        release(offsets);
    }
    vkDestroyPipelineLayout(device, layout, NULL);
    vkDestroyDescriptorPool(device, dpool, NULL);
    vkDestroyDescriptorSetLayout(device, set, NULL);
    vkDestroyFence(device, fence, NULL);
    vkDestroyCommandPool(device, pool, NULL);
    vkDestroyDevice(device, NULL);
    vkDestroyInstance(instance, NULL);
    return 0;
}
