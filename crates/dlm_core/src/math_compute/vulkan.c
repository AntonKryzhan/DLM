#include <stdint.h>
#include <stddef.h>
#include <stdlib.h>
#include <stdbool.h>
#include <string.h>

#ifdef DLM_MATH_STATIC
#define DM_API
#else
#define DM_API static
#endif

enum {
    DM_F32_MATRIX, DM_F64_MATRIX, DM_F32_VECTOR, DM_F64_VECTOR, DM_U32_NTT,
    DM_F32_MATRIX_TILED, DM_F64_MATRIX_TILED, DM_SHADER_COUNT
};

typedef struct {
    uint32_t word[8];
    uint32_t x, y;
} DmDispatch;

typedef struct {
    const void *input;
    size_t input_bytes, bytes;
} DmTransfer;

typedef enum { DM_BACKEND_AUTO, DM_BACKEND_CPU, DM_BACKEND_VULKAN, DM_BACKEND_HARDWARE } DmBackend;

static DmBackend dm_backend(void) {
    const char *value = getenv("DLM_MATH_BACKEND");
    if (value && strcmp(value, "cpu") == 0) return DM_BACKEND_CPU;
    if (value && strcmp(value, "vulkan") == 0) return DM_BACKEND_VULKAN;
    if (value && strcmp(value, "hardware") == 0) return DM_BACKEND_HARDWARE;
    return DM_BACKEND_AUTO;
}

static bool dm_forced(DmBackend backend) {
    return backend == DM_BACKEND_VULKAN || backend == DM_BACKEND_HARDWARE;
}

#if defined(_WIN32) || defined(__linux__)
#ifdef _WIN32
#include <winsock2.h>
#include <windows.h>
typedef HMODULE DmLibrary;
static SRWLOCK dm_mutex = SRWLOCK_INIT;
static void dm_lock(void) { AcquireSRWLockExclusive(&dm_mutex); }
static void dm_unlock(void) { ReleaseSRWLockExclusive(&dm_mutex); }
static DmLibrary dm_open(void) { return LoadLibraryExW(L"vulkan-1.dll", NULL, LOAD_LIBRARY_SEARCH_SYSTEM32); }
static PFN_vkVoidFunction dm_symbol(DmLibrary l, const char *name) { return (PFN_vkVoidFunction)GetProcAddress(l, name); }
static void dm_close(DmLibrary l) { FreeLibrary(l); }
#else
#include <dlfcn.h>
#include <pthread.h>
typedef void *DmLibrary;
static pthread_mutex_t dm_mutex = PTHREAD_MUTEX_INITIALIZER;
static void dm_lock(void) { pthread_mutex_lock(&dm_mutex); }
static void dm_unlock(void) { pthread_mutex_unlock(&dm_mutex); }
static DmLibrary dm_open(void) { return dlopen("libvulkan.so.1", RTLD_NOW | RTLD_LOCAL); }
static PFN_vkVoidFunction dm_symbol(DmLibrary l, const char *name) { return (PFN_vkVoidFunction)dlsym(l, name); }
static void dm_close(DmLibrary l) { dlclose(l); }
#endif

#define DM_VK_INSTANCE(X) \
    X(EnumeratePhysicalDevices) X(GetPhysicalDeviceProperties) X(GetPhysicalDeviceFeatures) \
    X(GetPhysicalDeviceQueueFamilyProperties) X(GetPhysicalDeviceMemoryProperties) \
    X(EnumerateDeviceExtensionProperties) X(CreateDevice) X(GetDeviceProcAddr)
#define DM_VK_DEVICE(X) \
    X(GetDeviceQueue) X(DeviceWaitIdle) X(CreateDescriptorSetLayout) X(DestroyDescriptorSetLayout) \
    X(CreateDescriptorPool) X(DestroyDescriptorPool) X(AllocateDescriptorSets) X(UpdateDescriptorSets) \
    X(CreatePipelineLayout) X(DestroyPipelineLayout) X(CreateShaderModule) X(DestroyShaderModule) \
    X(CreatePipelineCache) X(DestroyPipelineCache) X(CreateComputePipelines) X(DestroyPipeline) \
    X(CreateCommandPool) X(DestroyCommandPool) X(AllocateCommandBuffers) X(ResetCommandPool) \
    X(BeginCommandBuffer) X(EndCommandBuffer) X(CreateFence) X(DestroyFence) X(ResetFences) \
    X(WaitForFences) X(QueueSubmit) X(CreateSemaphore) X(DestroySemaphore) \
    X(CreateBuffer) X(DestroyBuffer) X(GetBufferMemoryRequirements) X(AllocateMemory) \
    X(FreeMemory) X(BindBufferMemory) X(MapMemory) X(UnmapMemory) X(FlushMappedMemoryRanges) \
    X(InvalidateMappedMemoryRanges) X(CmdBindPipeline) X(CmdBindDescriptorSets) X(CmdPushConstants) \
    X(CmdDispatch) X(CmdPipelineBarrier) X(CmdCopyBuffer) X(CreateQueryPool) X(DestroyQueryPool) \
    X(CmdResetQueryPool) X(CmdWriteTimestamp) X(GetQueryPoolResults)

#define DM_ADAPTER_TIMELINE 1u
#define DM_ADAPTER_SYNC2 2u
#define DM_ADAPTER_BUDGET 4u
#define DM_ADAPTER_DEDICATED 8u

enum { DM_MEMORY_AUTO, DM_MEMORY_STAGED, DM_MEMORY_MAPPED };
enum { DM_MEM_LOCAL = 1, DM_MEM_MAPPED = 2, DM_MEM_STAGING = 4, DM_MEM_HOST = 8 };

typedef struct {
    VkBuffer buffer;
    VkDeviceMemory memory;
    void *mapped;
    VkDeviceSize allocation_size;
    VkMemoryPropertyFlags flags;
} DmAllocation;

typedef struct {
    DmAllocation data, staging;
    size_t capacity;
    unsigned policy;
    bool readback;
} DmBuffer;

typedef struct {
    VkPhysicalDevice physical;
    VkPhysicalDeviceProperties properties;
    VkPhysicalDeviceFeatures features;
    VkPhysicalDeviceMemoryProperties memory;
    uint32_t index, api, family, caps, timestamps;
    VkDevice device;
    VkQueue queue;
    VkDescriptorSetLayout descriptors;
    VkDescriptorPool descriptor_pool;
    VkDescriptorSet set;
    VkPipelineLayout layout;
    VkPipelineCache cache;
    VkPipeline pipelines[DM_SHADER_COUNT];
    VkCommandPool pool;
    VkCommandBuffer command;
    VkFence fence;
    VkSemaphore timeline;
    uint64_t serial;
    VkQueryPool queries;
    PFN_vkWaitSemaphores WaitSemaphores;
    PFN_vkQueueSubmit2 QueueSubmit2;
    PFN_vkCmdPipelineBarrier2 CmdPipelineBarrier2;
    PFN_vkGetBufferMemoryRequirements2 GetBufferMemoryRequirements2;
    DmBuffer buffers[4];
    size_t bound_sizes[4];
    bool bound_valid, submitted, failed;
#define DM_DECLARE(name) PFN_vk##name name;
    DM_VK_DEVICE(DM_DECLARE)
#undef DM_DECLARE
} DmDevice;

typedef struct {
    DmLibrary library;
    VkInstance instance;
    uint32_t api, count;
    DmDevice *devices;
    PFN_vkDestroyInstance DestroyInstance;
    PFN_vkDestroyDevice DestroyDevice;
    PFN_vkGetPhysicalDeviceFeatures2 GetPhysicalDeviceFeatures2;
    PFN_vkGetPhysicalDeviceMemoryProperties2 GetPhysicalDeviceMemoryProperties2;
#define DM_DECLARE(name) PFN_vk##name name;
    DM_VK_INSTANCE(DM_DECLARE)
#undef DM_DECLARE
} DmRuntime;

/* The Rust declarations use the same fixed-width fields and field order. */
typedef struct {
    uint64_t local_bytes, mapped_bytes, budget_bytes;
    uint32_t index, device_type, vendor_id, device_id, api, family, caps, timestamps;
    uint32_t shader_float64, shader_int64, max_storage, max_shared;
    char name[VK_MAX_PHYSICAL_DEVICE_NAME_SIZE];
} DmVkInfo;

typedef struct {
    double gpu_ns;
    uint32_t index, memory_modes, timeline, sync2, timestamped, kernel;
} DmVkExecution;

static DmRuntime dm_runtime;
static bool dm_attempted, dm_ready;
static _Thread_local DmVkExecution dm_last;
static _Thread_local bool dm_has_last;

static void dm_free_allocation(DmDevice *d, DmAllocation *allocation) {
    if (allocation->mapped) d->UnmapMemory(d->device, allocation->memory);
    if (allocation->buffer) d->DestroyBuffer(d->device, allocation->buffer, NULL);
    if (allocation->memory) d->FreeMemory(d->device, allocation->memory, NULL);
    *allocation = (DmAllocation){0};
}

static void dm_free_buffer(DmDevice *d, DmBuffer *b) {
    dm_free_allocation(d, &b->staging);
    dm_free_allocation(d, &b->data);
    *b = (DmBuffer){0};
    d->bound_valid = false;
}

static void dm_release_device(DmRuntime *r, DmDevice *d) {
    if (!d->device) return;
    for (unsigned i = 0; i < 4; i++) dm_free_buffer(d, &d->buffers[i]);
    if (d->queries) d->DestroyQueryPool(d->device, d->queries, NULL);
    if (d->timeline) d->DestroySemaphore(d->device, d->timeline, NULL);
    if (d->fence) d->DestroyFence(d->device, d->fence, NULL);
    if (d->pool) d->DestroyCommandPool(d->device, d->pool, NULL);
    for (unsigned i = 0; i < DM_SHADER_COUNT; i++)
        if (d->pipelines[i]) d->DestroyPipeline(d->device, d->pipelines[i], NULL);
    if (d->cache) d->DestroyPipelineCache(d->device, d->cache, NULL);
    if (d->descriptor_pool) d->DestroyDescriptorPool(d->device, d->descriptor_pool, NULL);
    if (d->layout) d->DestroyPipelineLayout(d->device, d->layout, NULL);
    if (d->descriptors) d->DestroyDescriptorSetLayout(d->device, d->descriptors, NULL);
    r->DestroyDevice(d->device, NULL);
    d->device = VK_NULL_HANDLE;
    d->failed = true;
}

static void dm_release_runtime(DmRuntime *r) {
    for (uint32_t i = 0; i < r->count; i++) dm_release_device(r, &r->devices[i]);
    free(r->devices);
    if (r->instance) r->DestroyInstance(r->instance, NULL);
    if (r->library) dm_close(r->library);
    *r = (DmRuntime){0};
}

static void dm_exit(void) {
    dm_lock();
    dm_release_runtime(&dm_runtime);
    dm_ready = false;
    dm_unlock();
}

static uint32_t dm_queue_family(DmRuntime *r, DmDevice *d) {
    uint32_t count = 0;
    r->GetPhysicalDeviceQueueFamilyProperties(d->physical, &count, NULL);
    if (!count) return UINT32_MAX;
    VkQueueFamilyProperties *queues = calloc(count, sizeof(*queues));
    if (!queues) return UINT32_MAX;
    r->GetPhysicalDeviceQueueFamilyProperties(d->physical, &count, queues);
    uint32_t chosen = UINT32_MAX;
    unsigned best = 0;
    for (uint32_t i = 0; i < count; i++) {
        VkQueueFamilyProperties *q = &queues[i];
        if (!q->queueCount || !(q->queueFlags & VK_QUEUE_COMPUTE_BIT)) continue;
        unsigned score = 1 + (q->timestampValidBits != 0) + 2 * !(q->queueFlags & VK_QUEUE_GRAPHICS_BIT);
        if (score > best) { best = score; chosen = i; }
    }
    if (chosen != UINT32_MAX) {
        d->timestamps = queues[chosen].timestampValidBits;
        if (!(queues[chosen].queueFlags & VK_QUEUE_GRAPHICS_BIT)) d->caps |= DM_ADAPTER_DEDICATED;
    }
    free(queues);
    return chosen;
}

static unsigned dm_extensions(DmRuntime *r, VkPhysicalDevice physical) {
    uint32_t count = 0;
    if (r->EnumerateDeviceExtensionProperties(physical, NULL, &count, NULL) != VK_SUCCESS || !count) return 0;
    VkExtensionProperties *extensions = calloc(count, sizeof(*extensions));
    if (!extensions) return 0;
    unsigned mask = 0;
    VkResult status = r->EnumerateDeviceExtensionProperties(physical, NULL, &count, extensions);
    if (status == VK_SUCCESS || status == VK_INCOMPLETE) {
        for (uint32_t i = 0; i < count; i++) {
            const char *name = extensions[i].extensionName;
            if (strcmp(name, VK_KHR_TIMELINE_SEMAPHORE_EXTENSION_NAME) == 0) mask |= DM_ADAPTER_TIMELINE;
            if (strcmp(name, VK_KHR_SYNCHRONIZATION_2_EXTENSION_NAME) == 0) mask |= DM_ADAPTER_SYNC2;
            if (strcmp(name, VK_EXT_MEMORY_BUDGET_EXTENSION_NAME) == 0) mask |= DM_ADAPTER_BUDGET;
        }
    }
    free(extensions);
    return mask;
}

static void dm_probe_device(DmRuntime *r, DmDevice *d, VkPhysicalDevice physical, uint32_t index) {
    d->index = index;
    d->physical = physical;
    r->GetPhysicalDeviceProperties(physical, &d->properties);
    d->api = d->properties.apiVersion < r->api ? d->properties.apiVersion : r->api;
    r->GetPhysicalDeviceFeatures(physical, &d->features);
    r->GetPhysicalDeviceMemoryProperties(physical, &d->memory);
    d->family = dm_queue_family(r, d);
    if (d->api < VK_API_VERSION_1_1 || !r->GetPhysicalDeviceFeatures2) return;

    unsigned extensions = dm_extensions(r, physical);
    VkPhysicalDeviceTimelineSemaphoreFeatures timeline = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_TIMELINE_SEMAPHORE_FEATURES
    };
    VkPhysicalDeviceSynchronization2Features sync2 = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SYNCHRONIZATION_2_FEATURES
    };
    VkPhysicalDeviceFeatures2 features = { .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2 };
    if (d->api >= VK_API_VERSION_1_2 || (extensions & DM_ADAPTER_TIMELINE)) features.pNext = &timeline;
    if (d->api >= VK_API_VERSION_1_3 || (extensions & DM_ADAPTER_SYNC2)) {
        sync2.pNext = features.pNext;
        features.pNext = &sync2;
    }
    r->GetPhysicalDeviceFeatures2(physical, &features);
    if (timeline.timelineSemaphore) d->caps |= DM_ADAPTER_TIMELINE;
    if (sync2.synchronization2) d->caps |= DM_ADAPTER_SYNC2;
    if (r->GetPhysicalDeviceMemoryProperties2 && (extensions & DM_ADAPTER_BUDGET)) d->caps |= DM_ADAPTER_BUDGET;
}

static unsigned dm_rank(const DmDevice *d) {
    switch (d->properties.deviceType) {
    case VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU: return 4;
    case VK_PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU: return 3;
    case VK_PHYSICAL_DEVICE_TYPE_VIRTUAL_GPU: return 2;
    case VK_PHYSICAL_DEVICE_TYPE_CPU: return 0;
    default: return 1;
    }
}

static int dm_device_order(const void *a, const void *b) {
    const DmDevice *x = a, *y = b;
    unsigned rx = dm_rank(x), ry = dm_rank(y);
    if (rx != ry) return rx > ry ? -1 : 1;
    return (x->index > y->index) - (x->index < y->index);
}

static bool dm_init_runtime(DmRuntime *r) {
    r->library = dm_open();
    if (!r->library) return false;
    PFN_vkGetInstanceProcAddr get = (PFN_vkGetInstanceProcAddr)dm_symbol(r->library, "vkGetInstanceProcAddr");
    r->DestroyInstance = (PFN_vkDestroyInstance)dm_symbol(r->library, "vkDestroyInstance");
    r->DestroyDevice = (PFN_vkDestroyDevice)dm_symbol(r->library, "vkDestroyDevice");
    if (!get || !r->DestroyInstance || !r->DestroyDevice) return false;
    PFN_vkCreateInstance create = (PFN_vkCreateInstance)get(NULL, "vkCreateInstance");
    if (!create) return false;
    PFN_vkEnumerateInstanceVersion version = (PFN_vkEnumerateInstanceVersion)get(NULL, "vkEnumerateInstanceVersion");
    r->api = VK_API_VERSION_1_0;
    if (version && version(&r->api) != VK_SUCCESS) r->api = VK_API_VERSION_1_0;
    if (r->api > VK_API_VERSION_1_3) r->api = VK_API_VERSION_1_3;
    VkApplicationInfo app = {
        .sType = VK_STRUCTURE_TYPE_APPLICATION_INFO, .pApplicationName = "DLM", .apiVersion = r->api
    };
    VkInstanceCreateInfo info = { .sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, .pApplicationInfo = &app };
    if (create(&info, NULL, &r->instance) != VK_SUCCESS) return false;
#define DM_LOAD(name) r->name = (PFN_vk##name)get(r->instance, "vk" #name); if (!r->name) return false;
    DM_VK_INSTANCE(DM_LOAD)
#undef DM_LOAD
    if (r->api >= VK_API_VERSION_1_1) {
        r->GetPhysicalDeviceFeatures2 = (PFN_vkGetPhysicalDeviceFeatures2)get(r->instance, "vkGetPhysicalDeviceFeatures2");
        r->GetPhysicalDeviceMemoryProperties2 = (PFN_vkGetPhysicalDeviceMemoryProperties2)get(r->instance, "vkGetPhysicalDeviceMemoryProperties2");
    }
    for (unsigned attempt = 0; attempt < 4; attempt++) {
        uint32_t count = 0;
        if (r->EnumeratePhysicalDevices(r->instance, &count, NULL) != VK_SUCCESS) return false;
        if (!count) return true;
        VkPhysicalDevice *devices = calloc(count, sizeof(*devices));
        if (!devices) return false;
        VkResult status = r->EnumeratePhysicalDevices(r->instance, &count, devices);
        if (status == VK_INCOMPLETE) { free(devices); continue; }
        if (status != VK_SUCCESS) { free(devices); return false; }
        r->devices = calloc(count ? count : 1, sizeof(*r->devices));
        if (!r->devices) { free(devices); return false; }
        r->count = count;
        for (uint32_t i = 0; i < count; i++) dm_probe_device(r, &r->devices[i], devices[i], i);
        free(devices);
        qsort(r->devices, count, sizeof(*r->devices), dm_device_order);
        return true;
    }
    return false;
}

static bool dm_start(void) {
    if (!dm_attempted) {
        dm_attempted = true;
        dm_ready = dm_init_runtime(&dm_runtime);
        if (!dm_ready || atexit(dm_exit) != 0) {
            dm_release_runtime(&dm_runtime);
            dm_ready = false;
        }
    }
    return dm_ready;
}

static bool dm_init_device(DmRuntime *r, DmDevice *d) {
    const char *extensions[2];
    uint32_t count = 0;
    void *chain = NULL;
    VkPhysicalDeviceTimelineSemaphoreFeatures timeline = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_TIMELINE_SEMAPHORE_FEATURES, .timelineSemaphore = VK_TRUE
    };
    VkPhysicalDeviceSynchronization2Features sync2 = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SYNCHRONIZATION_2_FEATURES, .synchronization2 = VK_TRUE
    };
    if (d->caps & DM_ADAPTER_TIMELINE) {
        chain = &timeline;
        if (d->api < VK_API_VERSION_1_2) extensions[count++] = VK_KHR_TIMELINE_SEMAPHORE_EXTENSION_NAME;
    }
    if (d->caps & DM_ADAPTER_SYNC2) {
        sync2.pNext = chain;
        chain = &sync2;
        if (d->api < VK_API_VERSION_1_3) extensions[count++] = VK_KHR_SYNCHRONIZATION_2_EXTENSION_NAME;
    }
    float priority = 1.0f;
    VkDeviceQueueCreateInfo queue = {
        .sType = VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO, .queueFamilyIndex = d->family,
        .queueCount = 1, .pQueuePriorities = &priority
    };
    VkPhysicalDeviceFeatures features = { .shaderFloat64 = d->features.shaderFloat64 };
    VkDeviceCreateInfo info = {
        .sType = VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, .pNext = chain,
        .queueCreateInfoCount = 1, .pQueueCreateInfos = &queue, .pEnabledFeatures = &features,
        .enabledExtensionCount = count, .ppEnabledExtensionNames = extensions
    };
    if (r->CreateDevice(d->physical, &info, NULL, &d->device) != VK_SUCCESS) return false;
#define DM_LOAD(name) d->name = (PFN_vk##name)r->GetDeviceProcAddr(d->device, "vk" #name); if (!d->name) return false;
    DM_VK_DEVICE(DM_LOAD)
#undef DM_LOAD
    d->GetDeviceQueue(d->device, d->family, 0, &d->queue);
    if (d->api >= VK_API_VERSION_1_1)
        d->GetBufferMemoryRequirements2 = (PFN_vkGetBufferMemoryRequirements2)r->GetDeviceProcAddr(d->device, "vkGetBufferMemoryRequirements2");
    if (d->caps & DM_ADAPTER_TIMELINE) {
        const char *name = d->api >= VK_API_VERSION_1_2 ? "vkWaitSemaphores" : "vkWaitSemaphoresKHR";
        d->WaitSemaphores = (PFN_vkWaitSemaphores)r->GetDeviceProcAddr(d->device, name);
    }
    if (d->caps & DM_ADAPTER_SYNC2) {
        bool core = d->api >= VK_API_VERSION_1_3;
        d->QueueSubmit2 = (PFN_vkQueueSubmit2)r->GetDeviceProcAddr(d->device, core ? "vkQueueSubmit2" : "vkQueueSubmit2KHR");
        d->CmdPipelineBarrier2 = (PFN_vkCmdPipelineBarrier2)r->GetDeviceProcAddr(d->device, core ? "vkCmdPipelineBarrier2" : "vkCmdPipelineBarrier2KHR");
        if (!d->QueueSubmit2 || !d->CmdPipelineBarrier2) {
            d->QueueSubmit2 = NULL;
            d->CmdPipelineBarrier2 = NULL;
        }
    }
    VkDescriptorSetLayoutBinding bindings[4] = {0};
    for (uint32_t i = 0; i < 4; i++) bindings[i] = (VkDescriptorSetLayoutBinding){
        .binding = i, .descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,
        .descriptorCount = 1, .stageFlags = VK_SHADER_STAGE_COMPUTE_BIT
    };
    VkDescriptorSetLayoutCreateInfo descriptors = {
        .sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO, .bindingCount = 4, .pBindings = bindings
    };
    if (d->CreateDescriptorSetLayout(d->device, &descriptors, NULL, &d->descriptors) != VK_SUCCESS) return false;
    VkPushConstantRange push = { .stageFlags = VK_SHADER_STAGE_COMPUTE_BIT, .size = 8 * sizeof(uint32_t) };
    VkPipelineLayoutCreateInfo layout = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO, .setLayoutCount = 1,
        .pSetLayouts = &d->descriptors, .pushConstantRangeCount = 1, .pPushConstantRanges = &push
    };
    if (d->CreatePipelineLayout(d->device, &layout, NULL, &d->layout) != VK_SUCCESS) return false;
    VkPipelineCacheCreateInfo cache = { .sType = VK_STRUCTURE_TYPE_PIPELINE_CACHE_CREATE_INFO };
    if (d->CreatePipelineCache(d->device, &cache, NULL, &d->cache) != VK_SUCCESS) d->cache = VK_NULL_HANDLE;
    VkDescriptorPoolSize size = { .type = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, .descriptorCount = 4 };
    VkDescriptorPoolCreateInfo pool = {
        .sType = VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO, .maxSets = 1, .poolSizeCount = 1, .pPoolSizes = &size
    };
    if (d->CreateDescriptorPool(d->device, &pool, NULL, &d->descriptor_pool) != VK_SUCCESS) return false;
    VkDescriptorSetAllocateInfo alloc = {
        .sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO, .descriptorPool = d->descriptor_pool,
        .descriptorSetCount = 1, .pSetLayouts = &d->descriptors
    };
    if (d->AllocateDescriptorSets(d->device, &alloc, &d->set) != VK_SUCCESS) return false;
    VkCommandPoolCreateInfo cmd_pool = {
        .sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO, .flags = VK_COMMAND_POOL_CREATE_TRANSIENT_BIT,
        .queueFamilyIndex = d->family
    };
    if (d->CreateCommandPool(d->device, &cmd_pool, NULL, &d->pool) != VK_SUCCESS) return false;
    VkCommandBufferAllocateInfo cmd = {
        .sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, .commandPool = d->pool,
        .level = VK_COMMAND_BUFFER_LEVEL_PRIMARY, .commandBufferCount = 1
    };
    if (d->AllocateCommandBuffers(d->device, &cmd, &d->command) != VK_SUCCESS) return false;
    if (d->WaitSemaphores) {
        VkSemaphoreTypeCreateInfo type = {
            .sType = VK_STRUCTURE_TYPE_SEMAPHORE_TYPE_CREATE_INFO, .semaphoreType = VK_SEMAPHORE_TYPE_TIMELINE
        };
        VkSemaphoreCreateInfo semaphore = { .sType = VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO, .pNext = &type };
        if (d->CreateSemaphore(d->device, &semaphore, NULL, &d->timeline) == VK_SUCCESS) return true;
        d->timeline = VK_NULL_HANDLE;
    }
    VkFenceCreateInfo fence = { .sType = VK_STRUCTURE_TYPE_FENCE_CREATE_INFO };
    return d->CreateFence(d->device, &fence, NULL, &d->fence) == VK_SUCCESS;
}

static bool dm_pipeline(DmDevice *d, unsigned kernel) {
    if (d->pipelines[kernel]) return true;
    static const struct { const uint32_t *words; size_t bytes; } codes[] = {
        {dm_spv_matmul32, sizeof(dm_spv_matmul32)}, {dm_spv_matmul64, sizeof(dm_spv_matmul64)},
        {dm_spv_vector32, sizeof(dm_spv_vector32)}, {dm_spv_vector64, sizeof(dm_spv_vector64)},
        {dm_spv_ntt, sizeof(dm_spv_ntt)},
        {dm_spv_matmul_tiled32, sizeof(dm_spv_matmul_tiled32)}, {dm_spv_matmul_tiled64, sizeof(dm_spv_matmul_tiled64)}
    };
    VkShaderModuleCreateInfo shader = {
        .sType = VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO, .codeSize = codes[kernel].bytes, .pCode = codes[kernel].words
    };
    VkShaderModule module = VK_NULL_HANDLE;
    if (d->CreateShaderModule(d->device, &shader, NULL, &module) != VK_SUCCESS) return false;
    VkComputePipelineCreateInfo pipeline = {
        .sType = VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO, .layout = d->layout,
        .stage = {
            .sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
            .stage = VK_SHADER_STAGE_COMPUTE_BIT, .module = module, .pName = "main"
        }
    };
    VkResult status = d->CreateComputePipelines(d->device, d->cache, 1, &pipeline, NULL, &d->pipelines[kernel]);
    d->DestroyShaderModule(d->device, module, NULL);
    if (status != VK_SUCCESS && d->pipelines[kernel]) {
        d->DestroyPipeline(d->device, d->pipelines[kernel], NULL);
        d->pipelines[kernel] = VK_NULL_HANDLE;
    }
    return status == VK_SUCCESS;
}

static unsigned dm_memory_score(VkMemoryPropertyFlags flags, bool mapped, bool readback) {
    if (!mapped) return flags & VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT ? 1 : 2;
    return 1 + ((flags & VK_MEMORY_PROPERTY_HOST_CACHED_BIT) ? (readback ? 4 : 1) : 0)
        + ((flags & VK_MEMORY_PROPERTY_HOST_COHERENT_BIT) ? (readback ? 1 : 4) : 0);
}

static bool dm_alloc_buffer(DmDevice *d, DmAllocation *buffer, size_t size, VkBufferUsageFlags usage,
                            VkMemoryPropertyFlags required, bool readback) {
    VkBufferCreateInfo create = {
        .sType = VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, .size = size,
        .usage = usage, .sharingMode = VK_SHARING_MODE_EXCLUSIVE
    };
    if (d->CreateBuffer(d->device, &create, NULL, &buffer->buffer) != VK_SUCCESS) return false;
    VkMemoryRequirements req;
    VkMemoryDedicatedRequirements dedicated = { .sType = VK_STRUCTURE_TYPE_MEMORY_DEDICATED_REQUIREMENTS };
    if (d->GetBufferMemoryRequirements2) {
        VkBufferMemoryRequirementsInfo2 info = {
            .sType = VK_STRUCTURE_TYPE_BUFFER_MEMORY_REQUIREMENTS_INFO_2, .buffer = buffer->buffer
        };
        VkMemoryRequirements2 out = { .sType = VK_STRUCTURE_TYPE_MEMORY_REQUIREMENTS_2, .pNext = &dedicated };
        d->GetBufferMemoryRequirements2(d->device, &info, &out);
        req = out.memoryRequirements;
    } else {
        d->GetBufferMemoryRequirements(d->device, buffer->buffer, &req);
    }
    uint32_t available = req.memoryTypeBits;
    while (available) {
        uint32_t best = UINT32_MAX;
        unsigned score = 0;
        for (uint32_t i = 0; i < d->memory.memoryTypeCount; i++) {
            VkMemoryPropertyFlags flags = d->memory.memoryTypes[i].propertyFlags;
            if (!(available & (1u << i)) || (flags & required) != required) continue;
            if (flags & (VK_MEMORY_PROPERTY_LAZILY_ALLOCATED_BIT | VK_MEMORY_PROPERTY_PROTECTED_BIT
                    | VK_MEMORY_PROPERTY_DEVICE_COHERENT_BIT_AMD)) continue;
            unsigned candidate = dm_memory_score(flags, (required & VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT) != 0, readback);
            if (candidate > score) { best = i; score = candidate; }
        }
        if (best == UINT32_MAX) break;
        available &= ~(1u << best);
        VkMemoryDedicatedAllocateInfo target = {
            .sType = VK_STRUCTURE_TYPE_MEMORY_DEDICATED_ALLOCATE_INFO, .buffer = buffer->buffer
        };
        VkMemoryAllocateInfo allocate = {
            .sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, .allocationSize = req.size, .memoryTypeIndex = best
        };
        if (dedicated.requiresDedicatedAllocation || dedicated.prefersDedicatedAllocation) allocate.pNext = &target;
        VkDeviceMemory memory = VK_NULL_HANDLE;
        if (d->AllocateMemory(d->device, &allocate, NULL, &memory) != VK_SUCCESS) continue;
        void *mapped = NULL;
        bool map = (required & VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT) != 0;
        if (map && d->MapMemory(d->device, memory, 0, VK_WHOLE_SIZE, 0, &mapped) != VK_SUCCESS) {
            d->FreeMemory(d->device, memory, NULL);
            continue;
        }
        if (d->BindBufferMemory(d->device, buffer->buffer, memory, 0) == VK_SUCCESS) {
            buffer->memory = memory;
            buffer->mapped = mapped;
            buffer->allocation_size = req.size;
            buffer->flags = d->memory.memoryTypes[best].propertyFlags;
            return true;
        }
        if (mapped) d->UnmapMemory(d->device, memory);
        d->FreeMemory(d->device, memory, NULL);
    }
    dm_free_allocation(d, buffer);
    return false;
}

static DmAllocation *dm_host(DmBuffer *b) {
    return b->staging.buffer ? &b->staging : &b->data;
}

static unsigned dm_memory_policy(void) {
    const char *value = getenv("DLM_VULKAN_MEMORY");
    if (value && strcmp(value, "staged") == 0) return DM_MEMORY_STAGED;
    if (value && strcmp(value, "mapped") == 0) return DM_MEMORY_MAPPED;
    return DM_MEMORY_AUTO;
}

static bool dm_buffer(DmDevice *d, DmBuffer *b, size_t size, bool host, bool readback, unsigned policy) {
    if (size <= b->capacity && policy == b->policy && (!host || dm_host(b)->mapped)
        && (!readback || b->readback)) return true;
    dm_free_buffer(d, b);
    const VkMemoryPropertyFlags visible = VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT;
    const VkMemoryPropertyFlags local = VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT;
    const VkBufferUsageFlags transfer = VK_BUFFER_USAGE_TRANSFER_SRC_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT;
    const VkBufferUsageFlags compute = transfer | VK_BUFFER_USAGE_STORAGE_BUFFER_BIT;
    bool direct = policy == DM_MEMORY_MAPPED || (policy == DM_MEMORY_AUTO
        && d->properties.deviceType != VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU);
    bool allocated = host && direct && dm_alloc_buffer(d, &b->data, size, compute, visible | local, readback);
    if (!allocated && dm_alloc_buffer(d, &b->data, size, compute, local, false)) {
        allocated = !host || dm_alloc_buffer(d, &b->staging, size, transfer, visible, readback);
        if (!allocated) dm_free_buffer(d, b);
    }
    if (!allocated && policy != DM_MEMORY_STAGED)
        allocated = dm_alloc_buffer(d, &b->data, size, compute, visible, readback);
    if (!allocated) return false;
    b->capacity = size;
    b->policy = policy;
    b->readback = readback;
    return true;
}

static bool dm_host_sync(DmDevice *d, DmAllocation *buffer, size_t bytes, bool readback) {
    if (buffer->flags & VK_MEMORY_PROPERTY_HOST_COHERENT_BIT) return true;
    VkDeviceSize atom = d->properties.limits.nonCoherentAtomSize;
    VkDeviceSize aligned = ((VkDeviceSize)bytes + atom - 1) & ~(atom - 1);
    VkMappedMemoryRange range = {
        .sType = VK_STRUCTURE_TYPE_MAPPED_MEMORY_RANGE, .memory = buffer->memory,
        .size = aligned <= buffer->allocation_size ? aligned : VK_WHOLE_SIZE
    };
    return (readback ? d->InvalidateMappedMemoryRanges(d->device, 1, &range)
                     : d->FlushMappedMemoryRanges(d->device, 1, &range)) == VK_SUCCESS;
}

static void dm_barrier(DmDevice *d, VkPipelineStageFlags from, VkAccessFlags writes,
                       VkPipelineStageFlags to, VkAccessFlags reads) {
    if (d->CmdPipelineBarrier2) {
        VkMemoryBarrier2 barrier = {
            .sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER_2, .srcStageMask = from, .srcAccessMask = writes,
            .dstStageMask = to, .dstAccessMask = reads
        };
        VkDependencyInfo dependency = {
            .sType = VK_STRUCTURE_TYPE_DEPENDENCY_INFO, .memoryBarrierCount = 1, .pMemoryBarriers = &barrier
        };
        d->CmdPipelineBarrier2(d->command, &dependency);
    } else {
        VkMemoryBarrier barrier = {
            .sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER, .srcAccessMask = writes, .dstAccessMask = reads
        };
        d->CmdPipelineBarrier(d->command, from, to, 0, 1, &barrier, 0, NULL, 0, NULL);
    }
}

static bool dm_submit(DmRuntime *r, DmDevice *d) {
    uint64_t value = d->serial + 1;
    VkResult status;
    if (d->QueueSubmit2) {
        VkCommandBufferSubmitInfo command = {
            .sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_SUBMIT_INFO, .commandBuffer = d->command
        };
        VkSemaphoreSubmitInfo signal = {
            .sType = VK_STRUCTURE_TYPE_SEMAPHORE_SUBMIT_INFO, .semaphore = d->timeline,
            .value = value, .stageMask = VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT
        };
        VkSubmitInfo2 submit = {
            .sType = VK_STRUCTURE_TYPE_SUBMIT_INFO_2, .commandBufferInfoCount = 1, .pCommandBufferInfos = &command,
            .signalSemaphoreInfoCount = d->timeline ? 1 : 0, .pSignalSemaphoreInfos = &signal
        };
        status = d->QueueSubmit2(d->queue, 1, &submit, d->fence);
    } else {
        VkTimelineSemaphoreSubmitInfo timeline = {
            .sType = VK_STRUCTURE_TYPE_TIMELINE_SEMAPHORE_SUBMIT_INFO,
            .signalSemaphoreValueCount = 1, .pSignalSemaphoreValues = &value
        };
        VkSubmitInfo submit = {
            .sType = VK_STRUCTURE_TYPE_SUBMIT_INFO, .pNext = d->timeline ? &timeline : NULL,
            .commandBufferCount = 1, .pCommandBuffers = &d->command,
            .signalSemaphoreCount = d->timeline ? 1 : 0, .pSignalSemaphores = &d->timeline
        };
        status = d->QueueSubmit(d->queue, 1, &submit, d->fence);
    }
    if (status == VK_SUCCESS && d->timeline) {
        VkSemaphoreWaitInfo wait = {
            .sType = VK_STRUCTURE_TYPE_SEMAPHORE_WAIT_INFO, .semaphoreCount = 1,
            .pSemaphores = &d->timeline, .pValues = &value
        };
        status = d->WaitSemaphores(d->device, &wait, UINT64_MAX);
        if (status == VK_SUCCESS) d->serial = value;
    } else if (status == VK_SUCCESS) {
        status = d->WaitForFences(d->device, 1, &d->fence, VK_TRUE, UINT64_MAX);
    }
    if (status == VK_SUCCESS) {
        d->submitted = true;
        return true;
    }
    d->DeviceWaitIdle(d->device);
    dm_release_device(r, d);
    return false;
}

static bool dm_record_timestamps(DmDevice *d) {
    const char *profile = getenv("DLM_VULKAN_PROFILE");
    if (!d->timestamps || !profile || strcmp(profile, "1") != 0) return false;
    if (!d->queries) {
        VkQueryPoolCreateInfo info = {
            .sType = VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO, .queryType = VK_QUERY_TYPE_TIMESTAMP, .queryCount = 2
        };
        if (d->CreateQueryPool(d->device, &info, NULL, &d->queries) != VK_SUCCESS) return false;
    }
    d->CmdResetQueryPool(d->command, d->queries, 0, 2);
    d->CmdWriteTimestamp(d->command, VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT, d->queries, 0);
    return true;
}

static unsigned dm_buffer_modes(DmDevice *d, const DmTransfer transfers[4]) {
    unsigned modes = 0;
    for (unsigned i = 0; i < 4; i++) {
        if (!transfers[i].bytes) continue;
        DmBuffer *b = &d->buffers[i];
        if (b->staging.buffer) modes |= DM_MEM_STAGING;
        else if (!(b->data.flags & VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT)) modes |= DM_MEM_HOST;
        else modes |= b->data.mapped ? DM_MEM_MAPPED : DM_MEM_LOCAL;
    }
    return modes;
}

static void dm_report_execution(DmDevice *d, const DmTransfer transfers[4], unsigned kernel, bool timestamp) {
    dm_last = (DmVkExecution){
        .index = d->index, .memory_modes = dm_buffer_modes(d, transfers),
        .timeline = d->timeline != VK_NULL_HANDLE, .sync2 = d->QueueSubmit2 != NULL, .kernel = kernel
    };
    uint64_t ticks[2];
    if (timestamp && d->GetQueryPoolResults(d->device, d->queries, 0, 2, sizeof(ticks), ticks, sizeof(uint64_t),
            VK_QUERY_RESULT_64_BIT | VK_QUERY_RESULT_WAIT_BIT) == VK_SUCCESS) {
        uint64_t elapsed = ticks[1] - ticks[0];
        if (d->timestamps < 64) elapsed &= (UINT64_C(1) << d->timestamps) - 1;
        dm_last.gpu_ns = (double)elapsed * d->properties.limits.timestampPeriod;
        dm_last.timestamped = true;
    }
    dm_has_last = true;
}

static bool dm_grid(const VkPhysicalDeviceLimits *limits, unsigned kernel, const DmDispatch *step,
                    uint32_t *x, uint32_t *y) {
    *x = step->x;
    *y = step->y;
    if (!*x || !*y) return false;
    if (kernel >= DM_F32_MATRIX_TILED) {
        *x = (step->word[3] + 15) / 16;
        *y = (step->word[1] + 15) / 16;
    } else if (kernel >= DM_F32_VECTOR) {
        uint32_t max_x = limits->maxComputeWorkGroupCount[0];
        *y = (*x - 1) / max_x + 1;
        if (*x > max_x) *x = max_x;
    }
    return *x <= limits->maxComputeWorkGroupCount[0] && *y <= limits->maxComputeWorkGroupCount[1];
}

static bool dm_prepare_buffers(DmDevice *d, const DmTransfer transfers[4], unsigned output_slot) {
    VkDescriptorBufferInfo buffers[4];
    VkWriteDescriptorSet writes[4];
    unsigned policy = dm_memory_policy();
    bool same_sizes = true;
    for (uint32_t i = 0; i < 4; i++) {
        size_t size = transfers[i].bytes ? transfers[i].bytes : 4, input = transfers[i].input_bytes;
        bool readback = i == output_slot;
        DmBuffer *b = &d->buffers[i];
        if (!dm_buffer(d, b, size, input || readback, readback, policy)) return false;
        if (input) {
            DmAllocation *host = dm_host(b);
            memcpy(host->mapped, transfers[i].input, input);
            memset((char *)host->mapped + input, 0, size - input);
            if (!dm_host_sync(d, host, size, false)) return false;
        }
        buffers[i] = (VkDescriptorBufferInfo){ .buffer = b->data.buffer, .range = size };
        writes[i] = (VkWriteDescriptorSet){
            .sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, .dstSet = d->set, .dstBinding = i,
            .descriptorCount = 1, .descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, .pBufferInfo = &buffers[i]
        };
        if (d->bound_sizes[i] != size) same_sizes = false;
    }
    if (!d->bound_valid || !same_sizes) {
        d->UpdateDescriptorSets(d->device, 4, writes, 0, NULL);
        for (unsigned i = 0; i < 4; i++) d->bound_sizes[i] = (size_t)buffers[i].range;
        d->bound_valid = true;
    }
    return true;
}

static bool dm_run(DmRuntime *r, DmDevice *d, unsigned shader, const DmDispatch *steps, size_t count,
                   const DmTransfer transfers[4], unsigned output_slot, void *output, size_t output_bytes) {
    const VkPhysicalDeviceLimits *limits = &d->properties.limits;
    bool matrix = shader <= DM_F64_MATRIX;
    if (limits->maxPerStageDescriptorStorageBuffers < 4 || limits->maxDescriptorSetStorageBuffers < 4
        || limits->maxComputeWorkGroupInvocations < 64 || limits->maxComputeWorkGroupSize[0] < (matrix ? 8u : 64u)
        || (matrix && limits->maxComputeWorkGroupSize[1] < 8)) return false;
    for (unsigned i = 0; i < 4; i++)
        if (transfers[i].bytes > limits->maxStorageBufferRange || transfers[i].input_bytes > transfers[i].bytes
            || (transfers[i].input_bytes && !transfers[i].input)) return false;
    unsigned kernel = shader;
    if (matrix && steps[0].word[1] >= 32 && steps[0].word[2] >= 16 && steps[0].word[3] >= 32
        && limits->maxComputeSharedMemorySize >= 4096 && dm_pipeline(d, shader + DM_F32_MATRIX_TILED))
        kernel = shader + DM_F32_MATRIX_TILED;
    for (size_t i = 0; i < count; i++) {
        uint32_t x, y;
        if (!dm_grid(limits, kernel, &steps[i], &x, &y)) return false;
    }
    if (!dm_pipeline(d, kernel) || !dm_prepare_buffers(d, transfers, output_slot)) return false;
    if (d->ResetCommandPool(d->device, d->pool, 0) != VK_SUCCESS
        || (d->fence && d->ResetFences(d->device, 1, &d->fence) != VK_SUCCESS)) return false;
    VkCommandBufferBeginInfo begin = {
        .sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO, .flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT
    };
    if (d->BeginCommandBuffer(d->command, &begin) != VK_SUCCESS) return false;
    bool timestamp = dm_record_timestamps(d);
    const VkPipelineStageFlags compute = VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT, transfer = VK_PIPELINE_STAGE_TRANSFER_BIT;
    const VkAccessFlags shader_rw = VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_SHADER_WRITE_BIT;
    if (d->submitted)
        dm_barrier(d, compute | transfer, VK_ACCESS_SHADER_WRITE_BIT | VK_ACCESS_TRANSFER_WRITE_BIT,
            compute | transfer, shader_rw | VK_ACCESS_TRANSFER_READ_BIT | VK_ACCESS_TRANSFER_WRITE_BIT);
    bool uploaded = false;
    for (unsigned i = 0; i < 4; i++) {
        DmBuffer *b = &d->buffers[i];
        if (b->staging.buffer && transfers[i].input_bytes) {
            VkBufferCopy copy = { .size = transfers[i].bytes };
            d->CmdCopyBuffer(d->command, b->staging.buffer, b->data.buffer, 1, &copy);
            uploaded = true;
        }
    }
    if (uploaded) dm_barrier(d, transfer, VK_ACCESS_TRANSFER_WRITE_BIT, compute, shader_rw);
    d->CmdBindPipeline(d->command, VK_PIPELINE_BIND_POINT_COMPUTE, d->pipelines[kernel]);
    d->CmdBindDescriptorSets(d->command, VK_PIPELINE_BIND_POINT_COMPUTE, d->layout, 0, 1, &d->set, 0, NULL);
    for (size_t i = 0; i < count; i++) {
        if (i) dm_barrier(d, compute, VK_ACCESS_SHADER_WRITE_BIT, compute, shader_rw);
        uint32_t x, y;
        dm_grid(limits, kernel, &steps[i], &x, &y);
        d->CmdPushConstants(d->command, d->layout, VK_SHADER_STAGE_COMPUTE_BIT, 0, sizeof(steps[i].word), steps[i].word);
        d->CmdDispatch(d->command, x, y, 1);
    }
    DmBuffer *result = &d->buffers[output_slot];
    if (result->staging.buffer) {
        dm_barrier(d, compute, VK_ACCESS_SHADER_WRITE_BIT, transfer, VK_ACCESS_TRANSFER_READ_BIT);
        VkBufferCopy copy = { .size = output_bytes };
        d->CmdCopyBuffer(d->command, result->data.buffer, result->staging.buffer, 1, &copy);
        dm_barrier(d, transfer, VK_ACCESS_TRANSFER_WRITE_BIT, VK_PIPELINE_STAGE_HOST_BIT, VK_ACCESS_HOST_READ_BIT);
    } else {
        dm_barrier(d, compute, VK_ACCESS_SHADER_WRITE_BIT, VK_PIPELINE_STAGE_HOST_BIT, VK_ACCESS_HOST_READ_BIT);
    }
    if (timestamp) d->CmdWriteTimestamp(d->command, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, d->queries, 1);
    if (d->EndCommandBuffer(d->command) != VK_SUCCESS || !dm_submit(r, d)) return false;
    DmAllocation *host = dm_host(result);
    if (!dm_host_sync(d, host, output_bytes, true)) return false;
    memcpy(output, host->mapped, output_bytes);
    dm_report_execution(d, transfers, kernel, timestamp);
    return true;
}

static bool dm_device_override(uint32_t *requested) {
    *requested = UINT32_MAX;
    const char *value = getenv("DLM_VULKAN_DEVICE");
    if (!value) return true;
    if (!*value) return false;
    uint64_t index = 0;
    for (; *value; value++) {
        if (*value < '0' || *value > '9') return false;
        index = index * 10 + (unsigned)(*value - '0');
        if (index >= UINT32_MAX) return false;
    }
    *requested = (uint32_t)index;
    return true;
}

DM_API int dlm_math_vulkan_device_info(uint32_t index, DmVkInfo *out) {
    dm_lock();
    DmRuntime *r = &dm_runtime;
    int result = dm_start() ? 0 : -1;
    if (result == 0 && index < r->count) {
        DmDevice *d = NULL;
        for (uint32_t i = 0; i < r->count; i++) if (r->devices[i].index == index) { d = &r->devices[i]; break; }
        VkPhysicalDeviceMemoryBudgetPropertiesEXT budget = {
            .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MEMORY_BUDGET_PROPERTIES_EXT
        };
        if (d->caps & DM_ADAPTER_BUDGET) {
            VkPhysicalDeviceMemoryProperties2 props = {
                .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MEMORY_PROPERTIES_2, .pNext = &budget
            };
            r->GetPhysicalDeviceMemoryProperties2(d->physical, &props);
        }
        *out = (DmVkInfo){
            .index = index, .device_type = d->properties.deviceType, .vendor_id = d->properties.vendorID,
            .device_id = d->properties.deviceID, .api = d->api, .family = d->family, .caps = d->caps,
            .timestamps = d->timestamps, .shader_float64 = d->features.shaderFloat64,
            .shader_int64 = d->features.shaderInt64, .max_storage = d->properties.limits.maxStorageBufferRange,
            .max_shared = d->properties.limits.maxComputeSharedMemorySize
        };
        memcpy(out->name, d->properties.deviceName, sizeof(out->name));
        uint32_t mapped = 0;
        for (uint32_t i = 0; i < d->memory.memoryTypeCount; i++) {
            VkMemoryType type = d->memory.memoryTypes[i];
            if (type.propertyFlags & VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT) mapped |= 1u << type.heapIndex;
        }
        for (uint32_t i = 0; i < d->memory.memoryHeapCount; i++) {
            VkMemoryHeap heap = d->memory.memoryHeaps[i];
            if (!(heap.flags & VK_MEMORY_HEAP_DEVICE_LOCAL_BIT)) continue;
            out->local_bytes += heap.size;
            out->budget_bytes += budget.heapBudget[i];
            if (mapped & (1u << i)) out->mapped_bytes += heap.size;
        }
        result = 1;
    }
    dm_unlock();
    return result;
}

DM_API int dlm_math_vulkan_last_execution(DmVkExecution *out) {
    if (!dm_has_last) return 0;
    *out = dm_last;
    return 1;
}

static bool dm_vulkan(unsigned shader, const DmDispatch *steps, size_t count,
                      const DmTransfer transfers[4], unsigned output_slot, void *output, size_t output_bytes,
                      uint64_t work) {
    dm_has_last = false;
    DmBackend backend = dm_backend();
    uint32_t requested;
    if (backend == DM_BACKEND_CPU || !dm_device_override(&requested) || !count || !output_bytes
        || output_slot >= 4 || output_bytes > transfers[output_slot].bytes) return false;
    uint64_t bytes = 0;
    for (unsigned i = 0; i < 4; i++) bytes += transfers[i].bytes;
    bool matrix = shader <= DM_F64_MATRIX, sparse = !matrix && steps[0].word[0] == 0;
    uint64_t traffic = work * (matrix ? 1u : sparse ? 16u : 8u);
    uint64_t overhead = bytes * (matrix ? 3u : 1u) + count * 32768u;
    if (!dm_forced(backend) && (work < (1u << 20) || traffic < overhead)) return false;
    dm_lock();
    bool ok = false;
    DmRuntime *r = &dm_runtime;
    if (dm_start()) {
        for (uint32_t i = 0; i < r->count; i++) {
            DmDevice *d = &r->devices[i];
            unsigned rank = dm_rank(d);
            if (d->failed || d->family == UINT32_MAX || (requested != UINT32_MAX && requested != d->index)
                || (backend == DM_BACKEND_HARDWARE && rank < 3) || (backend == DM_BACKEND_AUTO && !rank)
                || ((shader == DM_F64_MATRIX || shader == DM_F64_VECTOR) && !d->features.shaderFloat64)) continue;
            if (!d->device && !dm_init_device(r, d)) {
                dm_release_device(r, d);
                d->failed = true;
                continue;
            }
            ok = dm_run(r, d, shader, steps, count, transfers, output_slot, output, output_bytes);
            if (ok) break;
        }
    }
    dm_unlock();
    return ok;
}
#else
static bool dm_vulkan(unsigned shader, const DmDispatch *steps, size_t count,
                      const DmTransfer transfers[4], unsigned output_slot, void *output, size_t output_bytes,
                      uint64_t work) {
    (void)shader; (void)steps; (void)count; (void)transfers; (void)output_slot;
    (void)output; (void)output_bytes; (void)work;
    return false;
}
#endif
