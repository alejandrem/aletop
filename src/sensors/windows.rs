//! Windows sensor adapter. PowerShell and built-in CIM classes provide a
//! dependency-free first Windows backend; fan control is intentionally absent.

use super::{DiskInfo, MemoryInfo, NetworkInfo, ProcessInfo, Sensors};
use std::collections::HashMap;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
static PROCESS_CPU: OnceLock<Mutex<(Option<Instant>, HashMap<u32, f64>)>> = OnceLock::new();
static NETWORK_PREVIOUS: OnceLock<Mutex<Option<NetworkSnapshot>>> = OnceLock::new();
static NVME_QUERY_TICK: AtomicUsize = AtomicUsize::new(0);
static NVME_TEMP_CACHE: OnceLock<Mutex<Option<f64>>> = OnceLock::new();
static DXGI_ADAPTERS: OnceLock<HashMap<u64, (String, u32)>> = OnceLock::new();

struct NetworkSnapshot {
    interface: String,
    received: u64,
    sent: u64,
    sampled_at: Instant,
    peak_download: f64,
    peak_upload: f64,
}

struct GpuMetrics {
    name: String,
    temperature: Option<f64>,
    usage: Option<f64>,
    memory_usage: Option<f64>,
    power: Option<f64>,
}

pub(super) fn read() -> Sensors {
    let mut sensors = Sensors::empty();
    sensors.nvme_temp = *NVME_TEMP_CACHE
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let gpu = read_nvidia_metrics();
    if let Some(gpu) = &gpu {
        sensors.gpu_model = gpu.name.clone();
        sensors.gpu_temp = gpu.temperature;
        sensors.gpu_usage = gpu.usage.map(super::smoothing::smooth_gpu_usage);
        sensors.gpu_mem_usage = gpu.memory_usage.map(super::smoothing::smooth_gpu_mem_usage);
        sensors.gpu_power = gpu.power.map(super::smoothing::smooth_gpu_power);
    }
    let mut gpu_engine_usage: HashMap<(u64, usize), f64> = HashMap::new();
    let Some(output) = query() else { return sensors };
    let mut process_samples = Vec::new();
    let mut core_samples = Vec::new();
    let mut network_sample = None;

    for line in output.lines() {
        let fields: Vec<&str> = line.split('|').collect();
        match fields.first().copied() {
            Some("CPU") if fields.len() >= 4 => {
                sensors.cpu_usage = number(fields[1]).unwrap_or(0.0);
                sensors.cpu_cores = number(fields[2]).unwrap_or(0.0) as usize;
                sensors.cpu_model = fields[3].to_string();
            }
            Some("CORE") if fields.len() >= 3 => {
                if let (Ok(index), Some(usage)) = (fields[1].parse::<usize>(), number(fields[2])) {
                    core_samples.push((index, usage.clamp(0.0, 100.0)));
                }
            }
            Some("MEM") if fields.len() >= 3 => {
                let total = number(fields[1]).unwrap_or(0.0) / GIB;
                let available = number(fields[2]).unwrap_or(0.0) / GIB;
                sensors.memory = MemoryInfo {
                    total_gib: total,
                    used_gib: (total - available).max(0.0),
                    available_gib: available,
                    cached_gib: 0.0,
                    free_gib: available,
                };
            }
            Some("UP") if fields.len() >= 2 => {
                let secs = number(fields[1]).unwrap_or(0.0).max(0.0) as u64;
                sensors.uptime = format!("{:02}:{:02}:{:02}", secs / 86400, (secs % 86400) / 3600, (secs % 3600) / 60);
            }
            Some("DISK") if fields.len() >= 4 => {
                if let (Some(total), Some(free)) = (number(fields[2]), number(fields[3])) {
                    let used = (total - free).max(0.0);
                    sensors.disks.push(DiskInfo {
                        mount: fields[1].to_string(),
                        total_gib: total / GIB,
                        used_gib: used / GIB,
                        available_gib: free / GIB,
                        usage_pct: if total > 0.0 { used / total * 100.0 } else { 0.0 },
                    });
                }
            }
            Some("PROC") if fields.len() >= 5 => {
                if let (Ok(pid), Some(mem), Some(cpu_seconds)) = (
                    fields[1].parse::<u32>(), number(fields[3]), number(fields[4]),
                ) {
                    process_samples.push((pid, fields[2].to_string(), mem, cpu_seconds));
                }
            }
            Some("BAT") if fields.len() >= 3 => {
                sensors.battery_pct = fields[1].parse().ok();
                sensors.battery_status = Some(fields[2].to_string());
            }
            Some("TEMP") if fields.len() >= 2 => {
                sensors.acpi_temp = number(fields[1]);
            }
            Some("NVME") if fields.len() >= 2 => {
                sensors.nvme_temp = number(fields[1]);
                *NVME_TEMP_CACHE
                    .get_or_init(|| Mutex::new(None))
                    .lock()
                    .unwrap_or_else(|error| error.into_inner()) = sensors.nvme_temp;
            }
            Some("GPUENG") if fields.len() >= 5 => {
                if let (Ok(high), Ok(low), Ok(engine), Some(usage)) = (
                    u32::from_str_radix(fields[1].trim_start_matches("0x"), 16),
                    u32::from_str_radix(fields[2].trim_start_matches("0x"), 16),
                    fields[3].parse::<usize>(),
                    number(fields[4]),
                ) {
                    let luid = (u64::from(high) << 32) | u64::from(low);
                    let value = gpu_engine_usage.entry((luid, engine)).or_default();
                    *value = (*value + usage.max(0.0)).min(100.0);
                }
            }
            Some("NET") if fields.len() >= 5 => {
                if let (Ok(received), Ok(sent)) = (fields[2].parse::<u64>(), fields[3].parse::<u64>()) {
                    network_sample = Some((fields[1].to_string(), received, sent, fields[4].to_string()));
                }
            }
            _ => {}
        }
    }
    let adapters = dxgi_adapters();
    let mut amd_usage = None;
    let mut nvidia_usage = None;
    for ((luid, _engine), usage) in &gpu_engine_usage {
        if let Some((name, vendor)) = adapters.get(luid) {
            if *vendor == 0x1002 {
                sensors.igpu_model = name.clone();
                amd_usage = Some(amd_usage.unwrap_or(0.0_f64).max(*usage));
            } else if *vendor == 0x10de {
                nvidia_usage = Some(nvidia_usage.unwrap_or(0.0_f64).max(*usage));
            }
        }
    }
    if let Some(usage) = amd_usage {
        sensors.igpu_usage = Some(super::smoothing::smooth_igpu_usage(usage));
    }
    if sensors.gpu_usage.is_none() {
        if let Some(usage) = nvidia_usage {
            sensors.gpu_usage = Some(super::smoothing::smooth_gpu_usage(usage));
        }
    }
    if !core_samples.is_empty() {
        sensors.per_core_usage = vec![0.0; sensors.cpu_cores];
        for (index, usage) in core_samples {
            if let Some(value) = sensors.per_core_usage.get_mut(index) { *value = usage; }
        }
    }
    if let Some((interface, received, sent, ip_address)) = network_sample {
        sensors.network = Some(read_network_rates(interface, received, sent, ip_address));
    }
    let now = Instant::now();
    let process_cpu = PROCESS_CPU.get_or_init(|| Mutex::new((None, HashMap::new())));
    let mut previous = process_cpu.lock().unwrap_or_else(|error| error.into_inner());
    let elapsed = previous.0.map(|then| now.duration_since(then).as_secs_f64()).unwrap_or(0.0);
    let old_cpu = std::mem::take(&mut previous.1);
    for (pid, name, mem_bytes, cpu_seconds) in process_samples {
        let cpu_pct = old_cpu.get(&pid).map(|old| {
            if elapsed > 0.0 && sensors.cpu_cores > 0 {
                ((cpu_seconds - old).max(0.0) / elapsed / sensors.cpu_cores as f64 * 100.0).clamp(0.0, 100.0)
            } else { 0.0 }
        }).unwrap_or(0.0);
        previous.1.insert(pid, cpu_seconds);
        let total_bytes = sensors.memory.total_gib * GIB;
        sensors.processes.push(ProcessInfo {
            pid,
            name,
            user: "".into(),
            mem_pct: if total_bytes > 0.0 { mem_bytes / total_bytes * 100.0 } else { 0.0 },
            cpu_pct,
            mem_mb: mem_bytes / (1024.0 * 1024.0),
        });
    }
    previous.0 = Some(now);
    drop(previous);
    sensors.processes.sort_by(|a, b| b.mem_mb.total_cmp(&a.mem_mb));
    sensors.cpu_usage = super::smoothing::smooth_cpu_usage(sensors.cpu_usage);
    super::smoothing::record_usage_histories(
        sensors.cpu_usage, &sensors.per_core_usage, sensors.igpu_usage, sensors.gpu_usage,
    );
    super::smoothing::record_memory_usage(
        sensors.memory.used_gib,
        sensors.memory.available_gib,
        sensors.memory.cached_gib,
        sensors.memory.free_gib,
        sensors.memory.total_gib,
    );
    super::smoothing::record_disk_usage(
        &sensors.disks.iter().map(|disk| (disk.mount.clone(), disk.usage_pct)).collect::<Vec<_>>(),
    );
    super::smoothing::record_temperature_usage([
        sensors.cpu_temp, sensors.igpu_temp, sensors.gpu_temp,
        sensors.nvme_temp, sensors.acpi_temp, sensors.chipset_temp,
    ]);
    sensors
}

fn number(value: &str) -> Option<f64> { value.trim().parse().ok() }

fn dxgi_adapters() -> &'static HashMap<u64, (String, u32)> {
    DXGI_ADAPTERS.get_or_init(enumerate_dxgi_adapters)
}

#[repr(C)]
#[derive(Clone, Copy)]
struct DxgiLuid { low: u32, high: i32 }

#[repr(C)]
struct DxgiAdapterDesc1 {
    description: [u16; 128],
    vendor_id: u32,
    device_id: u32,
    sub_sys_id: u32,
    revision: u32,
    dedicated_video_memory: usize,
    dedicated_system_memory: usize,
    shared_system_memory: usize,
    adapter_luid: DxgiLuid,
    flags: u32,
}

#[repr(C)]
struct DxgiGuid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[link(name = "dxgi")]
unsafe extern "system" {
    fn CreateDXGIFactory1(iid: *const DxgiGuid, factory: *mut *mut std::ffi::c_void) -> i32;
}

fn enumerate_dxgi_adapters() -> HashMap<u64, (String, u32)> {
    const IID_DXGI_FACTORY1: DxgiGuid = DxgiGuid {
        data1: 0x770a_ae78,
        data2: 0xf26f,
        data3: 0x4dba,
        data4: [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87],
    };
    type ComMethod = unsafe extern "system" fn(*mut std::ffi::c_void) -> u32;
    type EnumAdapters1 = unsafe extern "system" fn(
        *mut std::ffi::c_void,
        u32,
        *mut *mut std::ffi::c_void,
    ) -> i32;
    type GetDesc1 = unsafe extern "system" fn(
        *mut std::ffi::c_void,
        *mut DxgiAdapterDesc1,
    ) -> i32;

    let mut adapters = HashMap::new();
    unsafe {
        let mut factory = std::ptr::null_mut();
        if CreateDXGIFactory1(&IID_DXGI_FACTORY1, &mut factory) < 0 || factory.is_null() {
            return adapters;
        }
        let factory_vtable = *(factory as *mut *mut *mut std::ffi::c_void);
        let enumerate: EnumAdapters1 = std::mem::transmute(*factory_vtable.add(12));
        let release_factory: ComMethod = std::mem::transmute(*factory_vtable.add(2));
        for index in 0..32 {
            let mut adapter = std::ptr::null_mut();
            if enumerate(factory, index, &mut adapter) < 0 || adapter.is_null() { break; }
            let adapter_vtable = *(adapter as *mut *mut *mut std::ffi::c_void);
            // IDXGIAdapter1::GetDesc1 follows IDXGIAdapter's three methods,
            // so its vtable slot is 10 (slots 0..2 are IUnknown).
            let get_desc: GetDesc1 = std::mem::transmute(*adapter_vtable.add(10));
            let release_adapter: ComMethod = std::mem::transmute(*adapter_vtable.add(2));
            let mut desc: DxgiAdapterDesc1 = std::mem::zeroed();
            if get_desc(adapter, &mut desc) >= 0 {
                let length = desc.description.iter().position(|ch| *ch == 0).unwrap_or(desc.description.len());
                let name = String::from_utf16_lossy(&desc.description[..length]);
                let luid = (u64::from(desc.adapter_luid.high as u32) << 32)
                    | u64::from(desc.adapter_luid.low);
                adapters.insert(luid, (name, desc.vendor_id));
            }
            release_adapter(adapter);
        }
        release_factory(factory);
    }
    adapters
}

fn read_network_rates(
    interface: String, received: u64, sent: u64, ip_address: String,
) -> NetworkInfo {
    let state = NETWORK_PREVIOUS.get_or_init(|| Mutex::new(None));
    let mut previous = state.lock().unwrap_or_else(|error| error.into_inner());
    let now = Instant::now();
    let (download, upload, peak_download, peak_upload) = match previous.as_ref() {
        Some(old) if old.interface == interface => {
            let seconds = now.duration_since(old.sampled_at).as_secs_f64();
            if seconds > 0.0 {
                let download = received.saturating_sub(old.received) as f64 / seconds / 1024.0;
                let upload = sent.saturating_sub(old.sent) as f64 / seconds / 1024.0;
                (download, upload, download.max(old.peak_download), upload.max(old.peak_upload))
            } else {
                (0.0, 0.0, old.peak_download, old.peak_upload)
            }
        }
        _ => (0.0, 0.0, 0.0, 0.0),
    };
    *previous = Some(NetworkSnapshot {
        interface: interface.clone(), received, sent, sampled_at: now,
        peak_download, peak_upload,
    });
    drop(previous);
    NetworkInfo {
        interface,
        ip_address,
        download_rate: super::smoothing::smooth_net_rx(download),
        upload_rate: super::smoothing::smooth_net_tx(upload),
        download_peak: peak_download,
        upload_peak: peak_upload,
        download_total: received as f64,
        upload_total: sent as f64,
    }
}

fn read_nvidia_metrics() -> Option<GpuMetrics> {
    let output = Command::new("nvidia-smi")
        .args([
            "--query-gpu=temperature.gpu,utilization.gpu,memory.used,memory.total,power.draw,name",
            "--format=csv,noheader,nounits",
        ])
        .output().ok()?;
    if !output.status.success() { return None; }
    let line = String::from_utf8(output.stdout).ok()?;
    let mut fields = line.trim().splitn(6, ',').map(str::trim);
    let temperature = fields.next().and_then(number);
    let usage = fields.next().and_then(number);
    let memory_used = fields.next().and_then(number);
    let memory_total = fields.next().and_then(number);
    let power = fields.next().and_then(number);
    let name = fields.next()?.to_string();
    let memory_usage = match (memory_used, memory_total) {
        (Some(used), Some(total)) if total > 0.0 => Some((used / total * 100.0).clamp(0.0, 100.0)),
        _ => None,
    };
    Some(GpuMetrics { name, temperature, usage, memory_usage, power })
}

fn query() -> Option<String> {
    // One PowerShell process per refresh keeps collection simple and avoids
    // adding a native dependency. Values are emitted as invariant numbers.
    let script = r#"
$ErrorActionPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$ci = [Globalization.CultureInfo]::InvariantCulture
$cpus = @(Get-CimInstance Win32_Processor)
if ($cpus.Count -gt 0) {
  $load = [math]::Round(($cpus | Measure-Object LoadPercentage -Average).Average, 1)
  $cores = ($cpus | Measure-Object NumberOfLogicalProcessors -Sum).Sum
  $name = ($cpus[0].Name -replace '\|','/').Trim()
  [Console]::WriteLine(('CPU|{0}|{1}|{2}' -f $load.ToString($ci), $cores, $name))
}
$gpuEngines = @{}
Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUEngine | ForEach-Object {
  $match = [regex]::Match($_.Name, 'luid_0x([0-9A-Fa-f]+)_0x([0-9A-Fa-f]+)_phys_\d+_eng_(\d+)_engtype_3D')
  if ($match.Success) {
    $high = $match.Groups[1].Value
    $low = $match.Groups[2].Value
    $engine = $match.Groups[3].Value
    $key = "$high|$low|$engine"
    if (-not $gpuEngines.ContainsKey($key)) { $gpuEngines[$key] = 0.0 }
    $gpuEngines[$key] += [double]$_.UtilizationPercentage
  }
}
foreach ($key in $gpuEngines.Keys) {
  $parts = $key -split '\|'
  [Console]::WriteLine(('GPUENG|0x{0}|0x{1}|{2}|{3}' -f $parts[0], $parts[1], $parts[2], $gpuEngines[$key].ToString($ci)))
}
Get-CimInstance Win32_PerfFormattedData_PerfOS_Processor | Where-Object { $_.Name -ne '_Total' } | ForEach-Object {
  [Console]::WriteLine(('CORE|{0}|{1}' -f $_.Name, $_.PercentProcessorTime))
}
$os = Get-CimInstance Win32_OperatingSystem
if ($os) {
  $total = [double]$os.TotalVisibleMemorySize * 1024
  $free = [double]$os.FreePhysicalMemory * 1024
  [Console]::WriteLine(('MEM|{0}|{1}' -f $total.ToString($ci), $free.ToString($ci)))
  $up = [math]::Max(0, ((Get-Date) - $os.LastBootUpTime).TotalSeconds)
  [Console]::WriteLine(('UP|{0}' -f $up.ToString($ci)))
}
Get-CimInstance Win32_LogicalDisk -Filter 'DriveType=3' | ForEach-Object {
  [Console]::WriteLine(('DISK|{0}|{1}|{2}' -f $_.DeviceID, $_.Size, $_.FreeSpace))
}
$route = Get-NetRoute -DestinationPrefix '0.0.0.0/0' |
  Sort-Object RouteMetric | Select-Object -First 1
$adapter = if ($route) { Get-NetAdapter -InterfaceIndex $route.InterfaceIndex }
if (-not $adapter) {
  $adapter = Get-NetAdapter | Where-Object { $_.Status -eq 'Up' } | Select-Object -First 1
}
if ($adapter) {
  $stats = Get-NetAdapterStatistics -Name $adapter.Name
  $ip = Get-NetIPAddress -InterfaceIndex $adapter.ifIndex -AddressFamily IPv4 |
    Where-Object { $_.IPAddress -notlike '169.254*' } | Select-Object -First 1 -ExpandProperty IPAddress
  if (-not $ip) { $ip = 'N/A' }
  $name = $adapter.Name -replace '\|','/'
  [Console]::WriteLine(('NET|{0}|{1}|{2}|{3}' -f $name, $stats.ReceivedBytes, $stats.SentBytes, $ip))
}
Get-Process | ForEach-Object {
  $cpu = if ($_.CPU) { [double]$_.CPU } else { 0.0 }
  [Console]::WriteLine(('PROC|{0}|{1}|{2}|{3}' -f $_.Id, ($_.ProcessName -replace '\|','/'), $_.WorkingSet64, $cpu.ToString($ci)))
}
Get-CimInstance Win32_Battery | Select-Object -First 1 | ForEach-Object {
  [Console]::WriteLine(('BAT|{0}|{1}' -f $_.EstimatedChargeRemaining, $_.BatteryStatus))
}
Get-CimInstance -Namespace root/wmi MSAcpi_ThermalZoneTemperature | Select-Object -First 1 | ForEach-Object {
  $c = ([double]$_.CurrentTemperature / 10) - 273.15
  [Console]::WriteLine(('TEMP|{0}' -f $c.ToString($ci)))
}
if ($env:ALETOP_QUERY_NVME -eq '1') {
  Get-PhysicalDisk | Where-Object { $_.BusType -eq 'NVMe' } | Select-Object -First 1 | ForEach-Object {
    $counter = Get-StorageReliabilityCounter -PhysicalDisk $_
    if ($counter.Temperature -gt 0) {
      [Console]::WriteLine(('NVME|{0}' -f $counter.Temperature))
    }
  }
}
"#;
    // Storage reliability counters are slower and usually change only every
    // few seconds, so keep them off most of the faster refreshes.
    let include_nvme = NVME_QUERY_TICK.fetch_add(1, Ordering::Relaxed) % 4 == 0;
    let nvme_flag = if include_nvme { "1" } else { "0" };
    let system_root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let powershell = std::path::PathBuf::from(system_root)
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    let output = Command::new(powershell)
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", script])
        .env("ALETOP_QUERY_NVME", nvme_flag)
        .output()
        .or_else(|_| {
            Command::new("powershell.exe")
                .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", script])
                .env("ALETOP_QUERY_NVME", nvme_flag)
                .output()
        })
        .ok()?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    // A failed optional CIM query can set a nonzero process status after
    // earlier queries have already produced useful readings. Keep that data.
    if output.status.success() || !stdout.trim().is_empty() {
        Some(stdout)
    } else {
        None
    }
}
