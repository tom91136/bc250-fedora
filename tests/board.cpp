// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Artur Andrzejczak <andrzejczak.artur@gmail.com>
// Copyright (c) 2026 Wei-Chen Lin
// the stale translation check is modified from akandr/bc250-rocm patches/seq_probe.c by Wei-Chen Lin, 2026
#define CL_TARGET_OPENCL_VERSION 120
#include <algorithm>
#include <csignal>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <filesystem>
#include <format>
#include <fstream>
#include <regex>
#include <set>
#include <sstream>
#include <string>
#include <vector>

#include <unistd.h>

#include <CL/cl.h>

namespace fs = std::filesystem;

namespace {

bool failed = false;

bool check(const char *name, bool passed, const std::string &detail) {
  std::puts(std::format("{} {}: {}", passed ? "ok  " : "FAIL", name, detail).c_str());
  failed |= !passed;
  return passed;
}

std::string read(const fs::path &path) {
  std::ifstream file(path, std::ios::binary);
  return {std::istreambuf_iterator<char>(file), {}};
}

std::string output_of(const char *command) {
  std::string text;
  if (FILE *pipe = popen(command, "r")) {
    char chunk[4096];
    while (const size_t n = std::fread(chunk, 1, sizeof chunk, pipe))
      text.append(chunk, n);
    pclose(pipe);
  }
  return text;
}

bool has_bc250_gpu() {
  std::error_code error;
  return std::ranges::any_of(fs::directory_iterator("/sys/bus/pci/devices", error), [](const fs::directory_entry &device) {
    return read(device.path() / "vendor") == "0x1002\n" && read(device.path() / "device") == "0x13fe\n";
  });
}

void check_options() {
  std::istringstream config(output_of("modprobe --show-config"));
  std::string wrong;
  int board = 0;
  for (std::string line; std::getline(config, line);) {
    std::istringstream words(line);
    std::string keyword, module, option;
    words >> keyword >> module;
    if (keyword != "options" || (module != "amdgpu" && module != "ttm")) continue;
    while (words >> option) {
      const auto equals = option.find('=');
      const std::string name = option.substr(0, equals), wanted = option.substr(equals + 1);
      board += name.starts_with("bc250_");
      if (read(fs::path("/sys/module") / module / "parameters" / name) != wanted + "\n") wrong += " " + module + "." + option;
    }
  }
  check("options", board && wrong.empty(), !board ? "no bc250 options are configured" : wrong.empty() ? "applied" : "not applied:" + wrong);
}

// large copies hang the board on its own SDMA firmware
void check_firmware() {
  const std::string header = output_of("xzcat /usr/lib/firmware/amdgpu/navi12_sdma.bin.xz | head -c 20");
  std::uint32_t wanted = 0, loaded = 0;
  if (header.size() == 20) std::memcpy(&wanted, header.data() + 16, sizeof wanted);
  for (int card = 0; card < 4 && !loaded; card++)
    loaded = std::strtoul(read(std::format("/sys/class/drm/card{}/device/fw_version/sdma_fw_version", card)).c_str(), nullptr, 0);
  check("sdma-firmware", wanted && loaded == wanted, std::format("loaded {:#x}, navi12 is {:#x}", loaded, wanted));
}

void check_compute_units() {
  std::error_code error;
  unsigned simds = 0;
  for (const auto &node : fs::directory_iterator("/sys/class/kfd/kfd/topology/nodes", error)) {
    std::istringstream properties(read(node.path() / "properties"));
    for (std::string key, value; properties >> key >> value;)
      if (key == "simd_count") simds += std::stoul(value);
  }
  check("compute-units", simds == 80, std::format("{} of 40", simds / 2));
}

void cl_ok(cl_int error, const char *call) {
  if (!error) return;
  check("opencl", false, std::format("{} returned {}", call, error));
  std::exit(1);
}

#define CL(call) cl_ok(call, #call)

struct Gpu {
  cl_device_id device{};
  cl_context context{};
  cl_command_queue queue{};

  Gpu() {
    cl_platform_id platforms[8];
    cl_uint count = 0;
    CL(clGetPlatformIDs(8, platforms, &count));
    for (cl_uint i = 0; i < std::min(count, 8U) && !device; i++) {
      char name[128] = {};
      clGetPlatformInfo(platforms[i], CL_PLATFORM_NAME, sizeof name - 1, name, nullptr);
      if (name == std::string_view("AMD Accelerated Parallel Processing"))
        clGetDeviceIDs(platforms[i], CL_DEVICE_TYPE_GPU, 1, &device, nullptr);
    }
    cl_int error = device ? CL_SUCCESS : CL_DEVICE_NOT_FOUND;
    cl_ok(error, "finding the ROCm GPU");
    context = clCreateContext(nullptr, 1, &device, nullptr, nullptr, &error);
    cl_ok(error, "clCreateContext");
    queue = clCreateCommandQueue(context, device, 0, &error);
    cl_ok(error, "clCreateCommandQueue");
  }

  cl_mem buffer(cl_mem_flags flags, size_t bytes) const {
    cl_int error;
    cl_mem memory = clCreateBuffer(context, flags, bytes, nullptr, &error);
    cl_ok(error, "clCreateBuffer");
    return memory;
  }
};

constexpr const char *work_source = R"cl(
__kernel void work(__global uint *d, uint inner, __global ulong *address) {
  size_t i = get_global_id(0);
  if (i == 0) address[0] = (ulong)d;
  uint x = d[i];
  for (uint k = 0; k < inner; k++) x = x * 1103515245u + 12345u;
  d[i] = x + 1;
}
)cl";

// a heavy dispatch, free, allocate again, dispatch: without the runlist flush the GPU
// keeps the old translation and loses stores from the second generation on
void check_stale_translations(const Gpu &gpu) {
  cl_int error;
  const char *source = work_source;
  cl_program program = clCreateProgramWithSource(gpu.context, 1, &source, nullptr, &error);
  cl_ok(error, "clCreateProgramWithSource");
  CL(clBuildProgram(program, 1, &gpu.device, "", nullptr, nullptr));
  cl_kernel kernel = clCreateKernel(program, "work", &error);
  cl_ok(error, "clCreateKernel");

  constexpr cl_uint inner = 6000, zero = 0;
  cl_uint expected = 0;
  for (cl_uint k = 0; k < inner; k++)
    expected = expected * 1103515245U + 12345U;
  expected++;

  cl_mem address = gpu.buffer(CL_MEM_WRITE_ONLY, sizeof(cl_ulong));
  std::set<cl_ulong> seen;
  int reused = 0;
  for (int generation = 1; generation <= 24; generation++) {
    const size_t n = (generation % 4 == 3 ? 6 : 8) << 20, local = 256, bytes = n * sizeof(cl_uint);
    std::vector<cl_uint> host(n);
    cl_ulong used = 0;
    cl_mem data = gpu.buffer(CL_MEM_READ_WRITE, bytes);
    CL(clEnqueueFillBuffer(gpu.queue, data, &zero, sizeof zero, 0, bytes, 0, nullptr, nullptr));
    CL(clSetKernelArg(kernel, 0, sizeof data, &data));
    CL(clSetKernelArg(kernel, 1, sizeof inner, &inner));
    CL(clSetKernelArg(kernel, 2, sizeof address, &address));
    CL(clEnqueueNDRangeKernel(gpu.queue, kernel, 1, nullptr, &n, &local, 0, nullptr, nullptr));
    CL(clEnqueueReadBuffer(gpu.queue, data, CL_TRUE, 0, bytes, host.data(), 0, nullptr, nullptr));
    CL(clEnqueueReadBuffer(gpu.queue, address, CL_TRUE, 0, sizeof used, &used, 0, nullptr, nullptr));
    CL(clReleaseMemObject(data));
    CL(clFinish(gpu.queue));
    if (const auto wrong = std::ranges::count_if(host, [&](cl_uint value) { return value != expected; })) {
      check("stale-translations", false, std::format("generation {}: {} of {} elements wrong", generation, wrong, n));
      return;
    }
    reused += !seen.insert(used).second;
  }
  check("stale-translations", reused, std::format("24 generations correct, {} on a reused address", reused));
}

void check_copies(const Gpu &gpu) {
  for (const size_t bytes : {(16UL << 10) + 4, 64UL << 10, 1UL << 20, 16UL << 20, 128UL << 20}) {
    std::vector<cl_uint> source(bytes / sizeof(cl_uint)), copy(source.size());
    for (size_t i = 0; i < source.size(); i++)
      source[i] = static_cast<cl_uint>(i * 2654435761U + bytes);
    cl_mem from = gpu.buffer(CL_MEM_ALLOC_HOST_PTR, bytes), to = gpu.buffer(CL_MEM_ALLOC_HOST_PTR, bytes);
    cl_mem device = gpu.buffer(CL_MEM_READ_WRITE, bytes);
    CL(clEnqueueWriteBuffer(gpu.queue, from, CL_TRUE, 0, bytes, source.data(), 0, nullptr, nullptr));
    CL(clEnqueueCopyBuffer(gpu.queue, from, device, 0, 0, bytes, 0, nullptr, nullptr));
    CL(clEnqueueCopyBuffer(gpu.queue, device, to, 0, 0, bytes, 0, nullptr, nullptr));
    CL(clEnqueueReadBuffer(gpu.queue, to, CL_TRUE, 0, bytes, copy.data(), 0, nullptr, nullptr));
    for (cl_mem memory : {from, device, to})
      CL(clReleaseMemObject(memory));
    if (source != copy) {
      check("copies", false, std::format("{} bytes arrived wrong", bytes));
      return;
    }
  }
  // KFD_QUEUE_TYPE_SDMA, _SDMA_XGMI and _SDMA_BY_ENG_ID
  std::error_code error;
  const bool sdma = std::ranges::any_of(fs::directory_iterator(std::format("/sys/class/kfd/kfd/proc/{}/queues", getpid()), error),
                                        [](const fs::directory_entry &queue) {
                                          const int type = std::atoi(read(queue.path() / "type").c_str());
                                          return type == 1 || type == 3 || type == 4;
                                        });
  check("copies", sdma, sdma ? "intact up to 128 MiB through SDMA" : "ROCm created no SDMA queue");
}

void check_hip() {
  if (std::system("command -v hipcc >/dev/null")) {
    std::puts("skip hip: hipcc is not installed");
    return;
  }
  const std::string program = fs::read_symlink("/proc/self/exe").replace_filename("hip").string();
  // the override would load gfx1010 code in place of the native code
  const int status = std::system(("env -u HSA_OVERRIDE_GFX_VERSION " + program).c_str());
  check("hip", !status, status ? "the HIP program failed" : "native gfx1013 code ran correctly");
}

void check_kernel_log() {
  const std::regex bad("Oops|BUG:|WARNING:|general protection fault|Unknown symbol|page fault \\(src_id|GPU reset begin|"
                       "runlist rebuild flush failed|unrecoverable state|timeout waiting for kiq fence|ring .* timeout,");
  std::istringstream log(output_of("dmesg"));
  std::string first;
  int lines = 0, matches = 0;
  for (std::string line; std::getline(log, line); lines++)
    if (std::regex_search(line, bad) && !matches++) first = line;
  check("kernel-log", lines && !matches,
        !lines    ? "cannot read it"
        : matches ? std::format("{} errors, first: {}", matches, first)
                  : "no errors");
}

} // namespace

int main() {
  std::setvbuf(stdout, nullptr, _IOLBF, 0);
  if (!has_bc250_gpu() || geteuid()) {
    std::puts("FAIL setup: run as root on a BC-250 (PCI 1002:13fe)");
    return 1;
  }
  std::signal(SIGALRM, [](int) {
    constexpr char message[] = "FAIL deadline: a check hung or ran too long\n";
    [[maybe_unused]] const auto written = write(STDOUT_FILENO, message, sizeof message - 1);
    _exit(1);
  });
  alarm(570);

  check_options();
  check_firmware();
  check_compute_units();
  // GPU work on a stock driver or firmware can hang the board until a power cycle
  if (!failed) {
    // ROCm leaves user SDMA queues off on gfx1013 unless asked
    setenv("HSA_ENABLE_SDMA", "1", 1);
    check_hip();
    const Gpu gpu;
    check_stale_translations(gpu);
    check_copies(gpu);
  }
  check_kernel_log();
  return failed;
}
