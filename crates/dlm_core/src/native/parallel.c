typedef struct dnp_lane dnp_lane;
typedef struct {
    dnp_lane *lanes;
    size_t queues, grain;
    bool serial;
    void (*visit)(void *, size_t);
    void *context;
    _Atomic bool failed;
} dnp_range;

struct dnp_lane {
    dn_task task;
    dnp_range *range;
    size_t home;
    _Alignas(64) _Atomic size_t next;
    size_t end;
};

static void dnp_worker(void *raw) {
    dnp_lane *lane = raw;
    dnp_range *range = lane->range;
    if (range->serial) {
        size_t first = atomic_load_explicit(&lane->next, memory_order_relaxed);
        for (size_t i = first; i < lane->end && !dn_task_cancelled(); ++i)
            range->visit(range->context, i);
        return;
    }
    /* Drain our contiguous partition, then steal unclaimed grains. Queues
       never grow, so a single pass suffices even if a worker starts late. */
    for (size_t hop = 0; hop < range->queues; ++hop) {
        dnp_lane *queue = &range->lanes[(lane->home + hop) % range->queues];
        size_t first = atomic_load_explicit(&queue->next, memory_order_relaxed);
        while (first < queue->end) {
            if (dn_task_cancelled()) return;
            size_t remaining = queue->end - first;
            size_t end = first + (remaining < range->grain ? remaining : range->grain);
            if (!atomic_compare_exchange_weak_explicit(&queue->next, &first, end,
                    memory_order_relaxed, memory_order_relaxed)) continue;
            for (size_t i = first; i < end; ++i) {
                if (i != first && dn_task_cancelled()) return;
                range->visit(range->context, i);
            }
            first = end;
        }
    }
}

static unsigned dn_parallel(dn_pool *pool, size_t first, size_t end, size_t grain,
                           void (*visit)(void *, size_t), void *context) {
    if (first >= end) return 2;
    if (dn_task_cancelled()) return 3;
    size_t chunks = 1 + (end - first - 1) / grain;
    size_t count = chunks < pool->workers ? chunks : pool->workers;
    if (count > pool->capacity) count = pool->capacity;
    /* All lanes are joined before returning. Borrow their task records and
       the captures for exactly that interval, with one slab for larger pools. */
    dnp_lane local[8];
    dnp_lane *lanes = count <= 8 ? local :
        dn_allocate_aligned(dn_size(count, sizeof *lanes), _Alignof(dnp_lane));
    dnp_range range = { .lanes = lanes, .grain = grain, .visit = visit, .context = context };
    atomic_init(&range.failed, false);
    for (size_t i = 0; i < count; ++i) {
        dnp_lane *lane = &lanes[i];
        lane->range = &range;
        lane->home = i;
        lane->task = (dn_task){ .pool = pool, .run = dnp_worker, .data = lane,
            .cancel_parent = dnc_current_task, .cancel_group = &range.failed };
        atomic_init(&lane->task.cancelled, false);
    }

    dnc_lock(&pool->sync);
    size_t used = pool->queued + pool->waiting_count + pool->polling;
    size_t available = pool->closing || used >= pool->capacity ? 0 : pool->capacity - used;
    size_t started = available < count ? available : count;
    range.serial = started == 1;
    range.queues = chunks / 4 < started ? 1 : started;
    for (size_t i = 0; i < range.queues; ++i) {
        size_t blocks = chunks / range.queues + (i < chunks % range.queues);
        atomic_init(&lanes[i].next, first);
        /* Only the last block can be partial or overflow first + blocks * grain. */
        lanes[i].end = i + 1 == range.queues ? end : first + blocks * grain;
        first = lanes[i].end;
    }
    for (size_t i = 0; i < started; ++i) {
        dn_task *task = &lanes[i].task;
        task->all_next = pool->tasks;
        pool->tasks = task;
        dnc_enqueue(pool, task);
    }
    if (started) dnc_signal(&pool->sync);
    dnc_unlock(&pool->sync);

    unsigned status = started ? 2 : 5;
    for (size_t i = 0; i < started; ++i) {
        unsigned result = dn_task_wait(&lanes[i].task, UINT32_MAX);
        if (result > status) status = result;
    }
    if (started) {
        /* The executor stays borrowed. Only other groups or owned tasks can
           have been prepended or removed while this group was running. */
        dnc_lock(&pool->sync);
        dn_task **link = &pool->tasks;
        while (*link != &lanes[started - 1].task) link = &(*link)->all_next;
        *link = lanes[0].task.all_next;
        dnc_unlock(&pool->sync);
    }
    if (lanes != local) dn_deallocate(lanes);
    if (status == 2 && dn_task_cancelled()) return 3;
    return status;
}

static void dn_parallel_check(unsigned status) {
    if (status == 3) dn_fail("parallel operation cancelled");
    if (status == 5) dn_fail("executor queue full or closed");
    if (status != 2) dn_fail("parallel callback failed");
}

typedef struct { size_t pending, node, end; } dnp_vertex;
typedef struct {
    dnp_vertex *order;
    void (*visit)(void *, size_t);
    void *context;
} dnp_graph;

static void dnp_visit_node(void *raw, size_t index) {
    dnp_graph *graph = raw;
    graph->visit(graph->context, graph->order[index].node);
}

/* CSR outgoing edges. Validate the entire graph before invoking user code,
   including cycles in components disconnected from the initial frontier. */
static void dnp_dag(dn_pool *pool, const size_t *offsets, size_t rows,
                    const size_t *edges, size_t len, size_t grain,
                    void (*visit)(void *, size_t), void *context) {
    if (!rows || offsets[0] || offsets[rows - 1] != len) dn_fail("invalid parallel DAG offsets");
    size_t n = rows - 1;
    for (size_t i = 0; i < n; ++i)
        if (offsets[i] > offsets[i + 1]) dn_fail("invalid parallel DAG offsets");
    if (!len) {
        dn_parallel_check(dn_parallel(pool, 0, n, grain, visit, context));
        return;
    }
    dnp_vertex local[64] = {0};
    dnp_vertex *v = n <= 64 ? local : dn_allocate(dn_size(n, sizeof *v));
    for (size_t i = 0; i < len; ++i) {
        if (edges[i] >= n) dn_fail("invalid parallel DAG successor");
        v[edges[i]].pending++;
    }
    size_t tail = 0;
    for (size_t i = 0; i < n; ++i)
        if (!v[i].pending) v[tail++].node = i;
    for (size_t first = 0; first < tail; first = v[first].end) {
        if (dn_task_cancelled()) dn_fail("parallel operation cancelled");
        v[first].end = tail;
        for (size_t i = first; i < v[first].end; ++i) {
            size_t id = v[i].node;
            for (size_t j = offsets[id]; j < offsets[id + 1]; ++j)
                if (!--v[edges[j]].pending) v[tail++].node = edges[j];
        }
    }
    if (tail != n) dn_fail("parallel DAG has a cycle");
    dnp_graph graph = { v, visit, context };
    unsigned status = 2;
    for (size_t first = 0; first < n && status == 2;) {
        size_t end = v[first].end, step = grain;
        /* Consecutive single-grain levels are a serial run. One lane
           preserves their order without resubmitting every link of a chain. */
        if (end - first <= grain) {
            while (end < n && v[end].end - end <= grain) end = v[end].end;
            step = end - first;
        }
        status = dn_parallel(pool, first, end, step, dnp_visit_node, &graph);
        first = end;
    }
    if (v != local) dn_deallocate(v);
    dn_parallel_check(status);
}

/* Read-only prefix offsets prove exclusive output spans. The callback receives
   no destination pointer; validation finishes before the first store. */
static void dnp_check_scatter(const uint32_t *offsets, size_t len, size_t n,
                              size_t lanes, size_t capacity) {
    if (n >= len) dn_fail("parallel_scatter_into offsets too short");
    if (offsets[n] > capacity) dn_fail("parallel_scatter_into destination too short");
    for (size_t i = 0; i < n; ++i)
        if (offsets[i] > offsets[i + 1] || offsets[i + 1] - offsets[i] > lanes)
            dn_fail("invalid parallel_scatter_into offsets");
}
