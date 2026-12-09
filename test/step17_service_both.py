import os, sys; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import json, subprocess, time, urllib.request, urllib.error
from photon_testlib import *
from segwit_addr import encode_segwit_address

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
PHOTOND = os.environ.get("PHOTOND", os.path.join(ROOT, "target", "release", "photond"))
ADMIN, PUBLIC = 18981, 18982

def prog(i): return hashlib.sha256(b"photon-test-key-%d" % i).digest()[:20]

def write_cfg(path):
    addrs = [encode_segwit_address("rbe", 0, list(prog(i))) for i in range(1, 5)]
    open(path, "w").write(f'''[service]
mode = "both"

[node]
rpc_url = "http://127.0.0.1:{RPCPORT}"
auth = "t:t"
poll_ms = 50

[pool]
network = "regtest"
payout_addresses = {json.dumps(addrs)}
refresh_secs = 0
spot_check = 2

[stratum]
listen = "127.0.0.1:18333"
initial_difficulty = 0.001

[ledger]
path = "{path}.db"

[public]
enabled = true
listen = "127.0.0.1:{PUBLIC}"

[api]
listen = "127.0.0.1:{ADMIN}"
ui_dir = "{os.path.join(ROOT, 'ui')}"

[explorer]
db_path = "{path}-explorer.db"
''')

def get(port, path):
    try:
        r = urllib.request.urlopen(f"http://127.0.0.1:{port}{path}", timeout=5)
        return r.status, json.loads(r.read() or b"null")
    except urllib.error.HTTPError as e:
        return e.code, None
    except OSError:
        return 0, None

with Harness("step17") as h:
    cfg = h.node.datadir + "-cfg.toml"
    for suf in (".db", "-explorer.db"):
        if os.path.exists(cfg + suf): os.remove(cfg + suf)
    write_cfg(cfg)
    d = subprocess.Popen([PHOTOND, "-c", cfg, "run"], stdout=open(cfg+".log","w"), stderr=subprocess.STDOUT)
    try:
        up = False
        for _ in range(150):
            try:
                if get(PUBLIC, "/api/blocks/tip/height")[0] == 200 or get(PUBLIC, "/api/v1/blocks")[0] == 200: up = True; break
            except Exception: pass
            time.sleep(0.2)
        h.check("service mode both starts with both listeners (no route collision)", up and d.poll() is None)
        s, pool_blocks = get(ADMIN, "/api/v1/blocks")
        h.check("the admin listener keeps its own /api/v1/blocks (pool blocks)", s == 200 and isinstance(pool_blocks, list))
        s, chain_blocks = get(PUBLIC, "/api/v1/blocks")
        h.check("the public listener serves the mempool.space /api/v1/blocks", s == 200 and bool(chain_blocks) and "id" in chain_blocks[0] and "tx_count" in chain_blocks[0], str(chain_blocks[:1])[:120])
        h.check("the public listener serves fee estimates", get(PUBLIC, "/api/v1/fees/recommended")[0] == 200)
        h.check("the admin listener does not serve the compatibility paths", get(ADMIN, "/api/v1/fees/recommended")[0] == 404)
        h.check("the admin listener keeps the native explorer API", get(ADMIN, "/explorer/v1/info")[0] == 200)
        st, dv = get(ADMIN, "/explorer/v1/difficulty")
        sc = dv["halving"]["schedule"] if st == 200 else []
        h.check("the halving schedule runs to the last era", len(sc) > 20 and sc[-1]["subsidy"] == 0 and sc[0]["subsidy"] > sc[1]["subsidy"] > 0 and sc[1]["issued"] > sc[0]["issued"], str(len(sc)))
        best = None
        a = encode_segwit_address("rbe", 0, list(prog(1)))
        h.node.rpc("generatetodescriptor", 3, f"addr({a})")
        last = None
        for _ in range(100):
            last = get(ADMIN, f"/explorer/v1/address/{a}/check")
            if last[0] == 200 and last[1]["node"]["nUtxo"] > 0: best = last[1]; break
            time.sleep(0.3)
        h.check("the node scan lists the unspent outputs of an address", bool(best) and len(best["unspents"]) == min(best["node"]["nUtxo"], 100) and all(k in best["unspents"][0] for k in ("txid", "n", "value", "height")), str(last)[:160])
        h.check("the scan balance is the sum of its outputs", bool(best) and (best["node"]["nUtxo"] > 100 or sum(u["value"] for u in best["unspents"]) == best["node"]["balance"]))
    finally:
        d.terminate(); d.wait(timeout=10)
