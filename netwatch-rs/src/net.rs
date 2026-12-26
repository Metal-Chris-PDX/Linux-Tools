use std::{collections::HashMap, process::Command, sync::{Arc, Mutex}, time::Instant};
pub struct IfaceRow { pub iface: String, pub status: String, pub ipv4: String, pub rx_spd: String, pub tx_spd: String, pub sess_rx: String, pub sess_tx: String }
pub struct PingState { pub sent: u64, pub lost: u64, pub status: String, pub in_flight: bool }
pub struct NetCollector {
    pub rows: Vec<IfaceRow>, pub rx_hist: Vec<f32>, pub tx_hist: Vec<f32>,
    pub iface_hist: HashMap<String, (Vec<f32>, Vec<f32>)>,
    pub established: usize, pub listen: usize, pub ping_state: Arc<Mutex<PingState>>,
    prev_stats: HashMap<String, (u64, u64, Instant)>, base_stats: HashMap<String, (u64, u64)>,
}
impl NetCollector {
    pub fn new() -> Self {
        let mut c = Self {
            rows: Vec::new(), rx_hist: vec![0.0; 60], tx_hist: vec![0.0; 60], iface_hist: HashMap::new(),
            established: 0, listen: 0, prev_stats: HashMap::new(), base_stats: HashMap::new(),
            ping_state: Arc::new(Mutex::new(PingState { sent: 0, lost: 0, status: "Latency: -- | Loss: 0%".into(), in_flight: false })),
        };
        c.refresh_all(); c
    }
    fn fmt_rate(b: f64) -> String { if b >= 1_048_576.0 { format!("{:.2} MB/s", b / 1_048_576.0) } else { format!("{:.1} KB/s", b / 1024.0) } }
    fn fmt_bytes(b: u64) -> String { if b >= 1_073_741_824 { format!("{:.2} GB", b as f64 / 1_073_741_824.0) } else { format!("{:.2} MB", b as f64 / 1_048_576.0) } }
    pub fn refresh_all(&mut self) {
        let now = Instant::now();
        let mut ips: HashMap<String, String> = HashMap::new();
        if let Ok(o) = Command::new("ip").args(["-4", "-o", "addr"]).output() {
            for l in String::from_utf8_lossy(&o.stdout).lines() {
                let p: Vec<&str> = l.split_whitespace().collect();
                if p.len() >= 4 { ips.insert(p[1].into(), p[3].split('/').next().unwrap_or("N/A").into()); }
            }
        }
        let (mut rows, mut tr, mut tt) = (Vec::new(), 0.0f32, 0.0f32);
        if let Ok(dev) = std::fs::read_to_string("/proc/net/dev") {
            for l in dev.lines().skip(2) {
                let Some((raw, d)) = l.split_once(':') else { continue };
                let iface = raw.trim().to_string();
                let p: Vec<&str> = d.split_whitespace().collect();
                if p.len() < 9 { continue; }
                let (rx, tx): (u64, u64) = (p[0].parse().unwrap_or(0), p[8].parse().unwrap_or(0));
                self.base_stats.entry(iface.clone()).or_insert((rx, tx));
                let status = std::fs::read_to_string(format!("/sys/class/net/{}/operstate", iface)).map(|s| s.trim().into()).unwrap_or_else(|_| "unknown".into());
                let (mut rs, mut ts) = (0.0, 0.0);
                if let Some(&(pr, pt, t0)) = self.prev_stats.get(&iface) {
                    let dt = now.duration_since(t0).as_secs_f64().max(0.001);
                    rs = rx.saturating_sub(pr) as f64 / dt; ts = tx.saturating_sub(pt) as f64 / dt;
                }
                self.prev_stats.insert(iface.clone(), (rx, tx, now));
                let (rx_kb, tx_kb) = ((rs / 1024.0) as f32, (ts / 1024.0) as f32);
                let hist = self.iface_hist.entry(iface.clone()).or_insert_with(|| (vec![0.0; 60], vec![0.0; 60]));
                hist.0.remove(0); hist.0.push(rx_kb); hist.1.remove(0); hist.1.push(tx_kb);
                if iface != "lo" { tr += rx_kb; tt += tx_kb; }
                let (br, bt) = self.base_stats[&iface];
                rows.push(IfaceRow { ipv4: ips.get(&iface).cloned().unwrap_or_else(|| "N/A".into()), iface, status, rx_spd: Self::fmt_rate(rs), tx_spd: Self::fmt_rate(ts), sess_rx: Self::fmt_bytes(rx.saturating_sub(br)), sess_tx: Self::fmt_bytes(tx.saturating_sub(bt)) });
            }
        }
        let (mut est, mut lst) = (0, 0);
        for path in ["/proc/net/tcp", "/proc/net/tcp6", "/proc/net/udp", "/proc/net/udp6"] {
            if let Ok(c) = std::fs::read_to_string(path) {
                for l in c.lines().skip(1) { match l.split_whitespace().nth(3) { Some("01") => est += 1, Some("0A") | Some("07") => lst += 1, _ => {} } }
            }
        }
        self.rows = rows; self.rx_hist.remove(0); self.rx_hist.push(tr); self.tx_hist.remove(0); self.tx_hist.push(tt); self.established = est; self.listen = lst;
    }
    pub fn spawn_ping(&self, target: String, active: bool) {
        let t = target.trim().to_string();
        if !active || t.is_empty() { return; }
        let ps = Arc::clone(&self.ping_state);
        { let mut st = ps.lock().unwrap(); if st.in_flight { return; } st.in_flight = true; }
        std::thread::spawn(move || {
            let out = Command::new("ping").args(["-c", "1", "-W", "1", &t]).output();
            let mut st = ps.lock().unwrap(); st.sent += 1; st.in_flight = false;
            match out {
                Ok(r) if r.status.success() => {
                    let s = String::from_utf8_lossy(&r.stdout);
                    let ms = s.split("time=").nth(1).and_then(|x| x.split_whitespace().next()).map(|v| format!("{} ms", v)).unwrap_or_else(|| "OK".into());
                    st.status = format!("Latency: {} | Loss: {:.0}%", ms, (st.lost as f64 / st.sent.max(1) as f64) * 100.0);
                }
                _ => { st.lost += 1; st.status = format!("Latency: TIMEOUT | Loss: {:.0}%", (st.lost as f64 / st.sent.max(1) as f64) * 100.0); }
            }
        });
    }
    pub fn reset_counters(&mut self) {
        self.base_stats.clear(); self.rx_hist.fill(0.0); self.tx_hist.fill(0.0);
        for (rx, tx) in self.iface_hist.values_mut() { rx.fill(0.0); tx.fill(0.0); }
        if let Ok(mut st) = self.ping_state.lock() { st.sent = 0; st.lost = 0; st.status = "Latency: -- | Loss: 0%".into(); }
        self.refresh_all();
    }
}
