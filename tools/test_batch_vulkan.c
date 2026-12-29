// Standalone Vulkan 1.1 oracle. Run at the repository root with dlm,
// glslangValidator and spirv-val on PATH and Vulkan development headers.
//   for mode in map mask subgroup; do
//     dlm build lib/std/batch.dlm --spirv-kernel batch_match_flags --spirv-mode "$mode" -o "$mode.spv" || exit 1
//   done
//   cc -std=c11 -O2 tools/test_batch_vulkan.c -lvulkan -o test_batch_vulkan
//   ./test_batch_vulkan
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

enum { CAP = 2304, BYTES = CAP * sizeof(uint32_t) };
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
static Storage flags, result;

static void require(bool ok, const char *why) {
    if (!ok) {
        fprintf(stderr, "%s\n", why);
        exit(2);
    }
}

static uint32_t select_queue(VkInstance instance) {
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
        uint32_t count = 0;
        vkGetPhysicalDeviceQueueFamilyProperties(devices[i], &count, NULL);
        VkQueueFamilyProperties *families = calloc(count, sizeof(*families));
        require(families != NULL, "Cannot allocate queue list");
        vkGetPhysicalDeviceQueueFamilyProperties(devices[i], &count, families);
        for (uint32_t j = 0; j < count; ++j) {
            if (!(families[j].queueFlags & VK_QUEUE_COMPUTE_BIT)) continue;
            physical = devices[i];
            free(families);
            free(devices);
            return j;
        }
        free(families);
    }
    free(devices);
    fprintf(stderr, "No Vulkan 1.1 compute queue\n");
    exit(2);
}

static Storage storage(void) {
    Storage b = {0};
    VkBufferCreateInfo ci = {
        TYPE(BUFFER_CREATE_INFO), .size = BYTES, .usage = VK_BUFFER_USAGE_STORAGE_BUFFER_BIT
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
    VK(vkMapMemory(device, b.memory, 0, BYTES, 0, &ptr));
    b.mapped = ptr;
    return b;
}

static void release(Storage b) {
    vkUnmapMemory(device, b.memory);
    vkDestroyBuffer(device, b.buffer, NULL);
    vkFreeMemory(device, b.memory, NULL);
}

static VkPipeline pipeline(const char *path) {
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

static void dispatch(VkPipeline pipe, const uint32_t *args, uint32_t src, uint32_t dst,
                     uint32_t x, uint32_t y, uint32_t z) {
    VK(vkResetCommandBuffer(cmd, 0));
    VkDescriptorBufferInfo buffers[] = {
        {flags.buffer, 0, src * sizeof(uint32_t)}, {result.buffer, 0, dst * sizeof(uint32_t)}
    };
    VkWriteDescriptorSet writes[2];
    for (unsigned i = 0; i < COUNT(writes); ++i) {
        writes[i] = (VkWriteDescriptorSet){
            TYPE(WRITE_DESCRIPTOR_SET), .dstSet = descriptor, .dstBinding = i, .descriptorCount = 1,
            .descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, .pBufferInfo = &buffers[i]
        };
    }
    vkUpdateDescriptorSets(device, COUNT(writes), writes, 0, NULL);
    VkCommandBufferBeginInfo bi = {
        TYPE(COMMAND_BUFFER_BEGIN_INFO), .flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT
    };
    VK(vkBeginCommandBuffer(cmd, &bi));
    VkMemoryBarrier before = {
        TYPE(MEMORY_BARRIER), .srcAccessMask = VK_ACCESS_HOST_WRITE_BIT,
        .dstAccessMask = VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_SHADER_WRITE_BIT
    };
    vkCmdPipelineBarrier(cmd, VK_PIPELINE_STAGE_HOST_BIT, VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                         0, 1, &before, 0, NULL, 0, NULL);
    vkCmdBindPipeline(cmd, VK_PIPELINE_BIND_POINT_COMPUTE, pipe);
    vkCmdBindDescriptorSets(cmd, VK_PIPELINE_BIND_POINT_COMPUTE, layout, 0, 1, &descriptor, 0, NULL);
    vkCmdPushConstants(cmd, layout, VK_SHADER_STAGE_COMPUTE_BIT, 0, 3 * sizeof(uint32_t), args);
    vkCmdDispatch(cmd, x, y, z);
    VkMemoryBarrier after = {
        TYPE(MEMORY_BARRIER), .srcAccessMask = VK_ACCESS_SHADER_WRITE_BIT,
        .dstAccessMask = VK_ACCESS_HOST_READ_BIT
    };
    vkCmdPipelineBarrier(cmd, VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT, VK_PIPELINE_STAGE_HOST_BIT,
                         0, 1, &after, 0, NULL, 0, NULL);
    VK(vkEndCommandBuffer(cmd));
    VkSubmitInfo submit = {TYPE(SUBMIT_INFO), .commandBufferCount = 1, .pCommandBuffers = &cmd};
    VK(vkResetFences(device, 1, &fence));
    VK(vkQueueSubmit(queue, 1, &submit, fence));
    VK(vkWaitForFences(device, 1, &fence, VK_TRUE, 10000000000ull));
}

enum Shape { NORMAL, EXACT, EXTRA_GROUP, SHORT_SRC, SHORT_DST, BAD_Y, BAD_Z };

static void check(const char *file, VkPipeline pipe, bool packed, uint32_t n,
                  uint32_t required, uint32_t excluded, enum Shape shape) {
    uint32_t input[CAP], expected[CAP];
    uint32_t args[] = {n, required, excluded};
    uint32_t words = packed ? (n + 31) / 32 : n;
    uint32_t src = shape == EXACT ? n : shape == SHORT_SRC ? n - 1 : CAP;
    uint32_t dst = shape == EXACT ? words : shape == SHORT_DST ? words - 1 : CAP;
    // Dispatch one workgroup even for zero count to exercise the shader guard.
    uint32_t groups = n ? (n + 63) / 64 : 1;
    bool valid = src >= n && dst >= words && shape != BAD_Y && shape != BAD_Z;
    require(n <= CAP && src && dst && src <= CAP && dst <= CAP, "Invalid test range");
    uint32_t state = 0x72652ab1u ^ (n << 8) ^ required ^ excluded;
    for (unsigned i = 0; i < CAP; ++i) {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        input[i] = flags.mapped[i] = state;
        result.mapped[i] = 0xcc3369a5u ^ i;
        expected[i] = valid && i < words ? 0 : result.mapped[i];
    }
    if (valid) {
        for (unsigned i = 0; i < n; ++i) {
            uint32_t bit = (input[i] & required) == required && !(input[i] & excluded);
            if (packed) expected[i / 32] |= bit << (i % 32);
            else expected[i] = bit;
        }
    }
    dispatch(pipe, args, src, dst, groups + (shape == EXTRA_GROUP), 1 + (shape == BAD_Y), 1 + (shape == BAD_Z));
    require(!memcmp(input, flags.mapped, BYTES), "Shader modified its input");
    for (unsigned i = 0; i < CAP; ++i) {
        if (result.mapped[i] == expected[i]) continue;
        fprintf(stderr, "%s n=%u shape=%d required=%08x excluded=%08x word %u expected=%08x got=%08x\n",
                file, n, shape, required, excluded, i, expected[i], result.mapped[i]);
        exit(1);
    }
}

static void run(const char *file, bool packed) {
    VkPipeline pipe = pipeline(file);
    const uint32_t counts[] = {1, 31, 32, 33, 63, 64, 65, 2047, 2048, 2049};
    const uint32_t filters[][2] = {
        {0, 0}, {0x11, 0x40}, {1, 1}, {0, 0x80000000u}, {0x80000000u, 0x20}, {7, 0x18}, {1, 0}
    };
    const enum Shape shapes[] = {EXACT, EXTRA_GROUP, SHORT_SRC, SHORT_DST, BAD_Y, BAD_Z};
    for (size_t j = 0; j < COUNT(counts); ++j)
        for (size_t k = 0; k < COUNT(filters); ++k)
            check(file, pipe, packed, counts[j], filters[k][0], filters[k][1], NORMAL);
    check(file, pipe, packed, 0, 0, 0, NORMAL);
    for (size_t j = 0; j < COUNT(shapes); ++j)
        check(file, pipe, packed, 65, 1, 2, shapes[j]);
    printf("%s PASS %zu dispatches, input and guard tails unchanged\n",
           file, COUNT(counts) * COUNT(filters) + 1 + COUNT(shapes));
    vkDestroyPipeline(device, pipe, NULL);
}

int main(void) {
    VkApplicationInfo app = {
        TYPE(APPLICATION_INFO), .pApplicationName = "DLM batch oracle", .apiVersion = VK_API_VERSION_1_1
    };
    VkInstanceCreateInfo ic = {TYPE(INSTANCE_CREATE_INFO), .pApplicationInfo = &app};
    VkInstance instance;
    VK(vkCreateInstance(&ic, NULL, &instance));
    uint32_t family = select_queue(instance);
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
    VkDeviceCreateInfo dc = {
        TYPE(DEVICE_CREATE_INFO), .queueCreateInfoCount = 1, .pQueueCreateInfos = &qc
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
    flags = storage();
    result = storage();
    VkDescriptorSetLayoutBinding bindings[2];
    for (unsigned i = 0; i < COUNT(bindings); ++i) {
        bindings[i] = (VkDescriptorSetLayoutBinding){
            .binding = i, .descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,
            .descriptorCount = 1, .stageFlags = VK_SHADER_STAGE_COMPUTE_BIT
        };
    }
    VkDescriptorSetLayoutCreateInfo ls = {
        TYPE(DESCRIPTOR_SET_LAYOUT_CREATE_INFO), .bindingCount = COUNT(bindings), .pBindings = bindings
    };
    VkDescriptorSetLayout set;
    VK(vkCreateDescriptorSetLayout(device, &ls, NULL, &set));
    VkDescriptorPoolSize size = {.type = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, .descriptorCount = 2};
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
    VkPushConstantRange range = {.stageFlags = VK_SHADER_STAGE_COMPUTE_BIT, .size = 3 * sizeof(uint32_t)};
    VkPipelineLayoutCreateInfo pl = {
        TYPE(PIPELINE_LAYOUT_CREATE_INFO), .setLayoutCount = 1, .pSetLayouts = &set,
        .pushConstantRangeCount = 1, .pPushConstantRanges = &range
    };
    VK(vkCreatePipelineLayout(device, &pl, NULL, &layout));
    run("map.spv", false);
    run("mask.spv", true);
    if (supported) run("subgroup.spv", true);
    else puts("subgroup.spv skipped, compute basic and ballot required");
    vkDestroyPipelineLayout(device, layout, NULL);
    vkDestroyDescriptorPool(device, dpool, NULL);
    vkDestroyDescriptorSetLayout(device, set, NULL);
    vkDestroyFence(device, fence, NULL);
    vkDestroyCommandPool(device, pool, NULL);
    release(flags);
    release(result);
    vkDestroyDevice(device, NULL);
    vkDestroyInstance(instance, NULL);
    return 0;
}
