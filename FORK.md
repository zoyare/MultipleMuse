# Fork 说明

本仓库是 [hcy21i/MuseDesk](https://github.com/hcy21i/MuseDesk) 的 fork，基于上游 v1.2.5（commit 0d2ce2c），遵循 MIT License（见 [LICENSE](LICENSE)，版权归原作者 hcy21i 所有）。

与上游的主要区别：修复「直连」模式强制 `--no-proxy-server` 绕过 Windows 系统代理/TUN、导致 auth.muse.ai 连接超时（ERR_CONNECTION_TIMED_OUT）的问题。默认继承系统代理/TUN，账号未绑代理时走系统网络，代理为可选高级项；另新增 muse.ai 连通性诊断，并修复代理中继的监听队列、隧道超时与普通 HTTP 转发问题。详见《浏览器登录问题排查与修复说明》。
