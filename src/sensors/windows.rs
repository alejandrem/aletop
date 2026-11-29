//! Windows sensor adapter. PowerShell and built-in CIM classes provide a
//! dependency-free first Windows backend; fan control is intentionally absent.

use super::{DiskInfo, MemoryInfo, ProcessInfo, Sensors};
use std::collections::HashMap;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
static PROCESS_CPU: OnceLock<Mutex<(Option<Instant>, HashMap<u32, f64>)>> = OnceLock::new();

pub(super) fn read() -> Sensors {
    let mut sensors = Sensors::empty();
    sensors.gpu_temp = super::read_nvidia_temp();
    let Some(output) = query() else { return sensors };
    let mut process_samples = Vec::new();

    for line in output.lines() {
        let fields: Vec<&str> = line.split('|').collect();
        match fields.first().copied() {
            Some("CPU") if fields.len() >= 4 => {
                sensors.cpu_usage = number(fields[1]).unwrap_or(0.0);
                sensors.cpu_cores = number(fields[2]).unwrap_or(0.0) as usize;
                sensors.cpu_model = fields[3].to_string();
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
            _ => {}
        }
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
    super::smoothing::record_usage_histories(sensors.cpu_usage, &[], None, None);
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
"#;
    let system_root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let powershell = std::path::PathBuf::from(system_root)
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    let output = Command::new(powershell)
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .or_else(|_| {
            Command::new("powershell.exe")
                .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", script])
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
