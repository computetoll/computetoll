# Hardware support

| Hardware | Interface | Priority | v0.1 status |
|---|---|---|---|
| NVIDIA | NVML (`libnvidia-ml`, loaded at runtime) | P0 | **Implemented. Not yet validated on real NVIDIA hardware** (see below) |
| Mock | configuration | — | Implemented; used for all CI tests |
| CPU / RAM | OS APIs | P1 | Planned (v0.2) |
| AMD | AMD SMI / ROCm | P1 | Planned |
| Apple Silicon | supported system telemetry | P1 | Planned |
| Intel | Level Zero | P2 | Planned |
| Browser | WebGPU | P2 | Planned (no claim of visibility into browser GPU use) |

## NVIDIA / NVML

- Uses `nvml-wrapper` 0.13 at runtime. The CUDA Toolkit is **not** required; the NVIDIA driver is.
- **Linux:** `libnvidia-ml.so.1` through the dynamic linker's normal search, which does not include the working
  directory.
- **Windows:** `nvml.dll` is loaded only from an absolute path: `%SystemRoot%\System32\nvml.dll`, then
  `%ProgramFiles%\NVIDIA Corporation\NVSMI\nvml.dll`. It is never loaded by bare name, because that would let
  Windows search the application and working directories.
- **macOS and other platforms:** NVML is not compiled at all.
- NVML is loaded only by commands that need hardware (`devices`, `watch`, `status`, `doctor`, `quote` with a
  requester, `simulate-request`, `leases accept` and `leases start`).
- Devices are identified and re-opened by UUID. A device whose UUID cannot be read is skipped.
- Reads: name, UUID, total and used memory, GPU utilisation, temperature, power draw, driver version and
  compute processes (PID and GPU memory).
- Each metric that fails is reported as `unavailable` with a reason (`not_supported`, `no_permission`,
  `driver_error`, `device_lost`), never as 0.
- A missing library, a driver that isn't loaded or a lack of permission is reported by `devices` and `doctor`
  as backend status. It is never a crash.
- A device that cannot be opened is skipped; the others are still listed.
- Build without NVML: `cargo build -p compute-toll --no-default-features`.

**Validation gap:** the NVML code compiles on every platform, and its failure paths run in CI and on macOS
(where NVML is absent). Its success paths have not yet been run against a physical NVIDIA GPU. Please run
`compute-toll init && compute-toll devices --json && compute-toll doctor` on a Linux or Windows machine with an
NVIDIA driver and report the results.

## Mock

`hardware.backend: mock` in `config.yaml` (set by `init --simulate`). Devices and their metrics are
configurable, and a metric set to `null` is reported as unavailable:

```yaml
hardware:
  backend: mock
  mock:
    devices:
      - name: Mock GPU
        memory_total_mib: 24576
        utilization_percent: 3
        temperature_celsius: 41
        power_watts: 28
      - name: Busy GPU
        utilization_percent: 95
        temperature_celsius: null   # → unavailable (not supported)
```

`auto` never falls back to mock. Simulated devices appear only when you ask for them.
