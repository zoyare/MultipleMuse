# MultipleMuse

Windows 桌面 Muse 多账号管理工具：单窗口左侧账号栏切换，
每个账号一个独立 WebView2 profile 内嵌打开 muse.ai，
登录态隔离、互不串号；也可以弹出为独立窗口或用外部浏览器打开。

当前版本 **v0.12.2**。版本历史见 [CHANGELOG.md](CHANGELOG.md)。

> 设计参考了 [Cockpit Tools](https://github.com/jlcodes99/cockpit-tools)
> 的产品形态与架构思路（仪表盘卡片、托盘、独立 profile），单窗口侧栏
> 切换形态参考了叠号
> （[multi-agent-account-manager](https://github.com/tgai521/multi-agent-account-manager)，
> Apache-2.0）；本项目代码全部原创，未复制其源代码或素材。MIT 开源。

## 截图

真实运行截图（示例数据，非真实账号）：

![浅色主题仪表盘](docs/images/01-dashboard-light.png)

![深色主题（小窗口）](docs/images/02-dashboard-dark.png)

## 快速开始

### 方式一：下载安装包 / 绿色版

从本仓库 **Releases** 下载（尚未发 Release 时，可在
**Actions → Build Windows** 的运行记录里下载 Artifacts，
内含 NSIS 安装包、绿色版 zip 与 SHA256SUMS.txt）：

- **NSIS 安装包** `MultipleMuse_<版本号>_x64-setup.exe`：双击安装，
  按当前用户安装、无需管理员权限。
- **绿色版** `MultipleMuse-v<版本号>-portable-x64.zip`：解压直接运行，
  要求机器已有 WebView2 Runtime（Win10/11 通常自带）。
  数据存 `%APPDATA%/MultipleMuse`，删 exe 不等于删账号数据。

> 当前安装包未做代码签名，Windows SmartScreen 可能拦截，
> 点「更多信息 → 仍要运行」即可。

首次启动是空账号列表（不预置任何账号）：点「添加账号」起名，
点击账号在右侧内嵌页亲自登录 muse.ai。**默认继承 Windows
系统代理 / TUN**，程序不传强制直连参数；请先确保代理/TUN 已开启。

### 方式二：源码运行 / 构建

前置：Node.js 22+、Rust stable（MSVC）、Visual Studio C++ 构建工具。

```powershell
npm ci
npm run tauri dev     # 开发运行（或双击 启动MultipleMuse.cmd）
npm test              # 前端测试
cd src-tauri; cargo test; cd ..
npm run tauri build   # NSIS 安装包 + 绿色版 exe
```

`启动MultipleMuse.cmd` 会检查 Node/Rust、缺 `node_modules` 时自动
安装，并把构建缓存放到解压所在盘的 `cargo-target`。

## 功能（v0.12.2）

- **账号管理**：自添加账号（不硬编码）、重命名、备注、颜色、排序、
  分组与标签、删除（运行中可关闭并删除）、重置登录环境；
  按 6 个以上账号布局。
- **单窗口切换**：左侧账号栏点击切换内嵌账号页（保活不重载），
  仪表盘卡片墙、协作组视图、设置页；账号可弹出独立窗口，
  或用外部 Edge/Chrome 独立 profile 打开。连接器/OAuth 弹窗
  以独立窗口打开并与所属账号共用登录态。
- **系统代理继承**：默认零代理参数、继承系统代理/TUN（有回归测试
  禁止 `--no-proxy-server`）；每账号独立代理为高级选项、默认关。
- **配额**：侧边栏与仪表盘显示周额度已用%、进度条、重置时间；
  在账号页问一次额度或打开设置用量页后自动读取可见额度文本
  （只提取数字、不存聊天原文、他账号额度行过滤防串号），
  打开窗口与每小时自动刷新（设置可调间隔），手动录入兜底，
  读不到显示「未知」不编造；低量提醒与配额趋势。
- **下载**：聊天附件（blob/data/签名链接/保存选择器）落盘，
  默认保存到**程序所在盘的 Downloads 文件夹**（如 `E:\Downloads`，
  自动创建），设置可改目录；同名自动改名不覆盖，下载面板显示
  大小、完整路径与失败原因。
- **Skill / MCP**：从 GitHub 导入 Skill（SKILL.md）到本地库或
  存入某个 Muse 账号，聊天里一键填充调用（不自动发送、不执行脚本）；
  MCP 配置导入/管理，密钥在聊天、复制与备份中全程脱敏，
  程序不执行 MCP 命令、不连接 MCP 服务器。
- **悬浮窗**：置顶小窗显示各账号配额并快速切换，可折叠、拖动、
  透明度可调。
- **快捷键**：Ctrl+1~9 切账号、Ctrl+` 上一个、Ctrl+K 命令面板、
  Ctrl+Shift+M 悬浮窗（可自定义，系统级注册，冲突有提示）。
- **其他**：命令面板、备份导出/导入（不含登录态与代理密码）、
  未读红点、窗口位置记忆、重启恢复上次打开的账号、
  浅色/深色/跟随系统、中文+英文、开机自启（默认关）、
  系统托盘、单实例、连通性诊断、更新检查（手动安装）。

明确不做：保存/自动填充密码与验证码、绕过登录或风控、
指纹伪装、读取聊天内容、代理池/Clash 联动、唤醒定时任务。

## 安全边界

- 程序不接触、不存储密码与验证码；登录只发生在 Muse 官方页面。
- 账号元数据存本机 `%APPDATA%/MultipleMuse/accounts.json`
  （无 Muse 凭据；自设带密码的每账号代理时该密码明文在此文件，
  备份导出会剥离）；登录态在各账号 profile 目录，由 WebView2 托管。
- 不上传任何用户数据，无遥测。导入的 Skill/MCP 内容不执行。

## 文档

- [CHANGELOG.md](CHANGELOG.md) — 版本历史
- [docs/阶段12验收清单.md](docs/阶段12验收清单.md) — 实机验收项
- [docs/总验收清单.md](docs/总验收清单.md) — 合并验收清单
- [docs/自动更新配置.md](docs/自动更新配置.md) — 更新检查配置
- [docs/images/README.md](docs/images/README.md) — 截图说明

## 许可证

[MIT](LICENSE)
