import os, re, subprocess, sys, threading, time
import tkinter as tk
from tkinter import ttk

class NetWatchApp:
    def __init__(self, root):
        self.root = root
        self.root.title("Munin Network Monitor")
        self.root.geometry("920x620")
        self.root.configure(bg="#141414")

        self.prev_stats = {}
        self.base_stats = {}
        self.rx_hist = [0.0] * 60
        self.tx_hist = [0.0] * 60
        self.ping_sent = 0
        self.ping_lost = 0
        self.ping_status = "Idle"

        style = ttk.Style()
        style.theme_use("clam")
        style.configure("Treeview", background="#1e1e1e", fieldbackground="#1e1e1e", foreground="#e0e0e0", rowheight=26, borderwidth=0)
        style.configure("Treeview.Heading", background="#2a2a2a", foreground="#00e5ff", relief="flat")
        style.map("Treeview", background=[("selected", "#333333")])

        top = tk.Frame(root, bg="#141414", pady=8, padx=10)
        top.pack(side=tk.TOP, fill=tk.X)

        tk.Button(top, text="Refresh Now", command=self.refresh_all, bg="#262626", fg="#e0e0e0", relief="flat", padx=10).pack(side=tk.LEFT, padx=(0, 8))
        self.auto_var = tk.BooleanVar(value=True)
        tk.Checkbutton(top, text="Auto-Refresh (1s)", variable=self.auto_var, bg="#141414", fg="#e0e0e0", selectcolor="#262626", activebackground="#141414", activeforeground="#e0e0e0").pack(side=tk.LEFT, padx=(0, 8))
        tk.Button(top, text="Reset Counters", command=self.reset_counters, bg="#262626", fg="#e0e0e0", relief="flat", padx=10).pack(side=tk.LEFT)

        cols = ("iface", "status", "ipv4", "rx_spd", "tx_spd", "tot_rx", "tot_tx")
        headers = ("Interface", "Status", "IPv4", "RX Speed", "TX Speed", "Session RX", "Session TX")
        self.tree = ttk.Treeview(root, columns=cols, show="headings", height=6)
        for c, h in zip(cols, headers):
            self.tree.heading(c, text=h)
            self.tree.column(c, width=125, anchor=tk.CENTER)
        self.tree.pack(side=tk.TOP, fill=tk.X, padx=10, pady=(0, 8))

        self.canvas = tk.Canvas(root, bg="#1a1a1a", height=250, highlightthickness=1, highlightbackground="#333333")
        self.canvas.pack(side=tk.TOP, fill=tk.BOTH, expand=True, padx=10, pady=(0, 8))

        bot = tk.Frame(root, bg="#141414", pady=8, padx=10)
        bot.pack(side=tk.BOTTOM, fill=tk.X)

        tk.Label(bot, text="Ping:", bg="#141414", fg="#e0e0e0").pack(side=tk.LEFT)
        self.ping_target = tk.Entry(bot, width=16, bg="#262626", fg="#e0e0e0", insertbackground="#e0e0e0", relief="flat")
        self.ping_target.insert(0, "1.1.1.1")
        self.ping_target.pack(side=tk.LEFT, padx=6)

        self.ping_var = tk.BooleanVar(value=True)
        tk.Checkbutton(bot, text="Active", variable=self.ping_var, bg="#141414", fg="#e0e0e0", selectcolor="#262626", activebackground="#141414", activeforeground="#e0e0e0").pack(side=tk.LEFT)
        self.ping_lbl = tk.Label(bot, text="Latency: -- | Loss: 0%", bg="#141414", fg="#00e5ff", padx=10)
        self.ping_lbl.pack(side=tk.LEFT)

        self.conn_lbl = tk.Label(bot, text="ESTABLISHED: 0 | LISTEN: 0", bg="#141414", fg="#e0e0e0")
        self.conn_lbl.pack(side=tk.RIGHT)

        self.refresh_all()
        self.schedule_loop()

    def fmt_rate(self, bps):
        if bps >= 1048576:
            return f"{bps / 1048576:.2f} MB/s"
        return f"{bps / 1024:.1f} KB/s"

    def fmt_bytes(self, b):
        if b >= 1073741824:
            return f"{b / 1073741824:.2f} GB"
        return f"{b / 1048576:.2f} MB"

    def get_ipv4_map(self):
        ips = {}
        try:
            out = subprocess.check_output(["ip", "-4", "-o", "addr"], text=True, timeout=1)
            for line in out.splitlines():
                parts = line.split()
                if len(parts) >= 4:
                    ips[parts[1]] = parts[3].split("/")[0]
        except Exception:
            pass
        return ips

    def parse_interfaces(self):
        now = time.time()
        ips = self.get_ipv4_map()
        rows = []
        tot_rx_rate, tot_tx_rate = 0.0, 0.0
        with open("/proc/net/dev", "r") as f:
            lines = f.readlines()[2:]
        for line in lines:
            if ":" not in line:
                continue
            iface, data = line.split(":", 1)
            iface = iface.strip()
            fields = data.split()
            rx, tx = int(fields[0]), int(fields[8])
            if iface not in self.base_stats:
                self.base_stats[iface] = (rx, tx)
            state_path = f"/sys/class/net/{iface}/operstate"
            status = open(state_path).read().strip() if os.path.exists(state_path) else "unknown"
            rx_spd, tx_spd = 0.0, 0.0
            if iface in self.prev_stats:
                prx, ptx, pt = self.prev_stats[iface]
                dt = max(now - pt, 0.001)
                rx_spd = max(0.0, (rx - prx) / dt)
                tx_spd = max(0.0, (tx - ptx) / dt)
            self.prev_stats[iface] = (rx, tx, now)
            if iface != "lo":
                tot_rx_rate += rx_spd / 1024.0
                tot_tx_rate += tx_spd / 1024.0
            sess_rx = max(0, rx - self.base_stats[iface][0])
            sess_tx = max(0, tx - self.base_stats[iface][1])
            rows.append((iface, status, ips.get(iface, "N/A"), self.fmt_rate(rx_spd), self.fmt_rate(tx_spd), self.fmt_bytes(sess_rx), self.fmt_bytes(sess_tx)))
        self.rx_hist = self.rx_hist[1:] + [tot_rx_rate]
        self.tx_hist = self.tx_hist[1:] + [tot_tx_rate]
        return rows

    def parse_connections(self):
        est, lst = 0, 0
        for path in ("/proc/net/tcp", "/proc/net/tcp6"):
            if os.path.exists(path):
                with open(path) as f:
                    for line in f.readlines()[1:]:
                        parts = line.split()
                        if len(parts) > 3:
                            if parts[3] == "01":
                                est += 1
                            elif parts[3] == "0A":
                                lst += 1
        for path in ("/proc/net/udp", "/proc/net/udp6"):
            if os.path.exists(path):
                with open(path) as f:
                    for line in f.readlines()[1:]:
                        parts = line.split()
                        if len(parts) > 3 and parts[3] == "07":
                            lst += 1
        return est, lst

    def draw_graph(self):
        self.canvas.delete("all")
        w = max(self.canvas.winfo_width(), 400)
        h = max(self.canvas.winfo_height(), 200)
        pad_l, pad_r, pad_t, pad_b = 65, 20, 25, 25
        gw, gh = w - pad_l - pad_r, h - pad_t - pad_b
        peak = max(10.0, max(self.rx_hist + self.tx_hist) * 1.15)

        for i in range(5):
            y = pad_t + (gh * i / 4.0)
            val = peak * (1.0 - i / 4.0)
            self.canvas.create_line(pad_l, y, w - pad_r, y, fill="#282828")
            lbl = f"{val/1024:.1f} MB/s" if val >= 1024 else f"{val:.0f} KB/s"
            self.canvas.create_text(pad_l - 8, y, text=lbl, anchor=tk.E, fill="#888888", font=("TkDefaultFont", 8))

        self.canvas.create_text(pad_l, 12, text="60s Throughput  |  ● RX (Download)   ● TX (Upload)", anchor=tk.W, fill="#e0e0e0", font=("TkDefaultFont", 9, "bold"))
        self.canvas.create_text(pad_l + 102, 12, text="●", anchor=tk.W, fill="#00e5ff")
        self.canvas.create_text(pad_l + 216, 12, text="●", anchor=tk.W, fill="#ff9100")

        for series, color in ((self.rx_hist, "#00e5ff"), (self.tx_hist, "#ff9100")):
            pts = []
            for idx, val in enumerate(series):
                x = pad_l + (gw * idx / 59.0)
                y = pad_t + gh - (min(val, peak) / peak) * gh
                pts.extend((x, y))
            if len(pts) >= 4:
                self.canvas.create_line(*pts, fill=color, width=2, smooth=False)

    def run_ping_bg(self):
        target = self.ping_target.get().strip()
        if not target or not self.ping_var.get():
            return
        def worker():
            self.ping_sent += 1
            try:
                out = subprocess.check_output(["ping", "-c", "1", "-W", "1", target], text=True, stderr=subprocess.DEVNULL)
                m = re.search(r"time=([\d.]+)\s*ms", out)
                ms = f"{m.group(1)} ms" if m else "OK"
                loss = (self.ping_lost / max(1, self.ping_sent)) * 100
                self.ping_status = f"Latency: {ms} | Loss: {loss:.0f}%"
            except Exception:
                self.ping_lost += 1
                loss = (self.ping_lost / max(1, self.ping_sent)) * 100
                self.ping_status = f"Latency: TIMEOUT | Loss: {loss:.0f}%"
        threading.Thread(target=worker, daemon=True).start()

    def reset_counters(self):
        self.base_stats.clear()
        self.rx_hist = [0.0] * 60
        self.tx_hist = [0.0] * 60
        self.ping_sent = 0
        self.ping_lost = 0
        self.refresh_all()

    def refresh_all(self):
        rows = self.parse_interfaces()
        self.tree.delete(*self.tree.get_children())
        for r in rows:
            self.tree.insert("", tk.END, values=r)
        est, lst = self.parse_connections()
        self.conn_lbl.config(text=f"ESTABLISHED: {est}  |  LISTEN: {lst}")
        self.ping_lbl.config(text=self.ping_status)
        self.draw_graph()

    def schedule_loop(self):
        if self.auto_var.get():
            self.refresh_all()
            self.run_ping_bg()
        self.root.after(1000, self.schedule_loop)

if __name__ == "__main__":
    root = tk.Tk()
    if "--self-test" in sys.argv:
        root.withdraw()
        app = NetWatchApp(root)
        app.refresh_all()
        print("SELF-TEST PASSED")
        sys.exit(0)
    app = NetWatchApp(root)
    root.mainloop()
