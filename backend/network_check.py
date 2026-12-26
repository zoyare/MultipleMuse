"""Plain-language reachability check for Muse hosts.

Direct TCP connect only: this measures whether the current network path
(system proxy/TUN included, since the OS routes the socket) can reach
Muse at all. It never binds a proxy or relay.
"""
import socket
from time import perf_counter

HOSTS = ("muse.ai", "auth.muse.ai")


def check_host(host, port=443, timeout=4.0):
    started = perf_counter()
    try:
        with socket.create_connection((host, port), timeout=timeout):
            pass
    except socket.gaierror:
        return {"host": host, "ok": False, "error": "DNS 解析失败"}
    except TimeoutError:
        return {"host": host, "ok": False, "error": "连接超时"}
    except OSError as error:
        return {"host": host, "ok": False, "error": f"连接失败（{error.strerror or error}）"}
    return {"host": host, "ok": True, "ms": round((perf_counter() - started) * 1000)}


def check_muse_network(hosts=HOSTS, timeout=4.0):
    results = [check_host(host, timeout=timeout) for host in hosts]
    failed = [r for r in results if not r["ok"]]
    if not failed:
        summary = "muse.ai 与 auth.muse.ai 均可达，当前网络可以直接打开 Muse。"
    else:
        names = "、".join(f"{r['host']}（{r['error']}）" for r in failed)
        summary = (
            f"{names} 在当前网络下不可达。账号默认继承系统网络设置，"
            "请确认系统代理/TUN 已开启且节点可用；若仍超时，再给账号绑定一条可用线路。"
            "程序不会绕过系统代理，也无法让不可达的域名直连成功。"
        )
    return {"ok": not failed, "results": results, "summary": summary}
