// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Artur Andrzejczak <andrzejczak.artur@gmail.com>
// Copyright (c) 2026 Wei-Chen Lin
// modified from akandr/bc250-rocm patches/compute_probe.c by Wei-Chen Lin, 2026
#include <cstdio>
#include <string_view>
#include <vector>

#include <hip/hip_runtime.h>

__global__ void work(unsigned *data, unsigned inner) {
  const unsigned i = blockIdx.x * blockDim.x + threadIdx.x;
  unsigned x = data[i];
  for (unsigned k = 0; k < inner; k++)
    x = x * 1103515245U + 12345U;
  data[i] = x + 1;
}

#define HIP(call)                                                                                                                          \
  if (const hipError_t error = call) return std::printf("%s: %s\n", #call, hipGetErrorString(error)), 1

int main() {
  hipDeviceProp_t properties;
  HIP(hipGetDeviceProperties(&properties, 0));
  if (!std::string_view(properties.gcnArchName).starts_with("gfx1013"))
    return std::printf("the HIP device is %s, not gfx1013\n", properties.gcnArchName), 1;
  constexpr unsigned blocks = 4096, threads = 256, inner = 500;
  constexpr size_t n = size_t{blocks} * threads, bytes = n * sizeof(unsigned);
  unsigned expected = 0;
  for (unsigned k = 0; k < inner; k++)
    expected = expected * 1103515245U + 12345U;
  expected++;
  unsigned *data = nullptr;
  HIP(hipMalloc(&data, bytes));
  HIP(hipMemset(data, 0, bytes));
  work<<<blocks, threads>>>(data, inner);
  HIP(hipGetLastError());
  std::vector<unsigned> host(n);
  HIP(hipMemcpy(host.data(), data, bytes, hipMemcpyDeviceToHost));
  HIP(hipFree(data));
  for (const unsigned value : host)
    if (value != expected) return std::puts("wrong results"), 1;
  return 0;
}
