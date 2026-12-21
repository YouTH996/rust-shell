use crate::Ui;
use anyhow::{Result, ensure};
use serde::Serialize;
use std::time::{Duration, Instant};
use sysinfo::{Disks, Networks, ProcessRefreshKind, ProcessesToUpdate, System};

#[derive(Serialize, Default)]
struct Stats {
    host: String,
    os: String,
    uptime: u64,
    cpu: f32,
    memory: [u64; 2],
    swap: [u64; 2],
    down: u64,
    up: u64,
    disks: Vec<(String, u64, u64)>,
    processes: Vec<(String, f32, u64)>,
    memory_processes: Vec<(String, f32, u64)>,
}

pub fn local(ui: &Ui) -> Result<()> {
    let mut system = System::new()?;
    let mut networks = Networks::new_with_refreshed_list()?;
    let mut disks = Disks::new_with_refreshed_list()?;
    let mut last = Instant::now();
    let host = System::host_name().unwrap_or_else(|_| "本机".into());
    let os = System::long_os_version().unwrap_or_else(|_| "Windows".into());
    system.refresh_cpu_all();
    loop {
        system.refresh_memory();
        system.refresh_cpu_usage();
        system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing().with_cpu().with_memory(),
        );
        networks.refresh(true);
        disks.refresh(true);
        let elapsed = last.elapsed().as_secs_f64().max(0.1);
        last = Instant::now();
        let mut stats = Stats {
            host: host.clone(),
            os: os.clone(),
            uptime: System::uptime().unwrap_or(0),
            cpu: system.global_cpu_usage(),
            memory: [system.used_memory(), system.total_memory()],
            swap: [system.used_swap(), system.total_swap()],
            ..Stats::default()
        };
        for (_, interface) in &networks {
            stats.down += (interface.received() as f64 / elapsed) as u64;
            stats.up += (interface.transmitted() as f64 / elapsed) as u64;
        }
        for disk in &disks {
            let total = disk.total_space();
            if total > 0 {
                stats.disks.push((
                    disk.mount_point().to_string_lossy().to_string(),
                    total.saturating_sub(disk.available_space()),
                    total,
                ));
            }
        }
        let cores = system.cpus().len().max(1) as f32;
        stats.processes = system
            .processes()
            .values()
            .filter(|p| p.pid().as_u32() != 0)
            .map(|p| {
                (
                    p.name().to_string_lossy().into_owned(),
                    p.cpu_usage() / cores,
                    p.memory(),
                )
            })
            .collect();
        stats
            .processes
            .sort_by(|a, b| b.1.total_cmp(&a.1).then(b.2.cmp(&a.2)));
        let mut by_memory = stats.processes.clone();
        by_memory.sort_by_key(|p| std::cmp::Reverse(p.2));
        stats.processes.truncate(8);
        by_memory.truncate(8);
        stats.memory_processes = by_memory;
        ui.emit("stats", stats);
        std::thread::sleep(Duration::from_secs(2));
    }
}

// Only constant commands go to the metrics channel. No path or user input is interpolated.
pub const LINUX_SAMPLE: &str = r#"
export LC_ALL=C
printf 'H '; hostname
printf 'O '; uname -sr
awk '{print "T",int($1)}' /proc/uptime
awk '/^cpu / {printf "C %.0f %.0f\n",$2+$3+$4+$5+$6+$7+$8+$9,$5+$6;exit}' /proc/stat
awk '/^MemTotal:/ {m=$2} /^MemAvailable:/ {a=$2} /^SwapTotal:/ {s=$2} /^SwapFree:/ {f=$2} END {printf "M %.0f %.0f %.0f %.0f\n",m,a,s,f}' /proc/meminfo
awk -F '[: ]+' 'NR>2 && $0 !~ /lo:/ {sub(/^ +/,"");r+=$2;t+=$10} END {printf "N %.0f %.0f\n",r,t}' /proc/net/dev
df -Pk -x tmpfs -x devtmpfs 2>/dev/null | awk 'NR>1 && $2>0 && ($1!="overlay" || $6=="/") {print "D",$2,$3,$6}' | head -20
ps -eo pcpu=,rss=,comm= --sort=-pcpu | head -8 | awk '{print "P",$0}'
ps -eo pcpu=,rss=,comm= --sort=-rss | head -8 | awk '{print "R",$0}'
"#;

#[derive(Default)]
pub struct Counter {
    last: Option<(Instant, u64, u64, u64, u64)>,
}

fn number(value: Option<&str>) -> u64 {
    value.and_then(|s| s.parse().ok()).unwrap_or(0)
}

impl Counter {
    fn parse(&mut self, data: &str) -> Result<Stats> {
        let mut stats = Stats::default();
        let (mut total, mut idle, mut rx, mut tx) = (0, 0, 0, 0);
        for line in data.lines() {
            let mut parts = line.split_whitespace();
            match parts.next() {
                Some("H") => stats.host = parts.collect::<Vec<_>>().join(" "),
                Some("O") => stats.os = parts.collect::<Vec<_>>().join(" "),
                Some("T") => stats.uptime = number(parts.next()),
                Some("C") => {
                    total = number(parts.next());
                    idle = number(parts.next())
                }
                Some("N") => {
                    rx = number(parts.next());
                    tx = number(parts.next())
                }
                Some("M") => {
                    for dst in [&mut stats.memory, &mut stats.swap] {
                        let all = number(parts.next()).saturating_mul(1024);
                        let free = number(parts.next()).saturating_mul(1024);
                        *dst = [all.saturating_sub(free), all];
                    }
                }
                Some("D") => {
                    let total = number(parts.next()).saturating_mul(1024);
                    let used = number(parts.next()).saturating_mul(1024);
                    stats
                        .disks
                        .push((parts.collect::<Vec<_>>().join(" "), used, total))
                }
                Some(kind @ ("P" | "R")) => {
                    let cpu = parts
                        .next()
                        .and_then(|s| s.parse::<f32>().ok())
                        .unwrap_or_default();
                    let mem = number(parts.next()).saturating_mul(1024);
                    let rows = if kind == "P" {
                        &mut stats.processes
                    } else {
                        &mut stats.memory_processes
                    };
                    rows.push((parts.collect::<Vec<_>>().join(" "), cpu, mem));
                }
                _ => {}
            }
        }
        ensure!(
            total > 0 && stats.memory[1] > 0,
            "此主机不支持 Linux /proc 监控"
        );
        if let Some((when, c, i, r, t)) = self.last {
            let ticks = total.saturating_sub(c);
            if ticks > 0 {
                stats.cpu =
                    100. * ticks.saturating_sub(idle.saturating_sub(i)) as f32 / ticks as f32;
            }
            let seconds = when.elapsed().as_secs_f64().max(0.01);
            stats.down = (rx.saturating_sub(r) as f64 / seconds) as u64;
            stats.up = (tx.saturating_sub(t) as f64 / seconds) as u64;
        }
        self.last = Some((Instant::now(), total, idle, rx, tx));
        Ok(stats)
    }
    pub fn report(&mut self, ui: &Ui, data: &[u8]) -> Result<()> {
        ui.emit("stats", self.parse(&String::from_utf8_lossy(data))?);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn linux_sample_deltas() {
        let mut c = Counter::default();
        assert!(c.parse("sh: permission denied").is_err());
        c.parse("C 100 70\nM 100 90 0 0\nN 500 500").unwrap();
        let s = c
            .parse("H dev\nC 200 145\nM 1024 256 128 64\nP 2.3 150 bash\nD 100 70 /\nN 4 8")
            .unwrap();
        assert_eq!(s.cpu, 25.);
        assert_eq!(s.memory, [768 * 1024, 1024 * 1024]);
        assert_eq!(s.swap, [65536, 131072]);
        assert_eq!(s.down, 0);
        assert_eq!(s.processes[0].0, "bash");
        assert_eq!(s.disks[0].1, 71680);
    }
}
