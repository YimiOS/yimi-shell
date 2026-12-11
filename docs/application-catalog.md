# 应用目录、图标与窗口身份契约

## 数据流

```mermaid
flowchart LR
  A[原生打包 / AppImage 导入] --> B[Info.toml 与图标资源]
  B --> C[desktop-index::bundle_entry / list_apps]
  C --> D[Files 列表与网格]
  C --> E[Launchpad]
  C --> F[Dock]
  G[Wayland app_id / X11 WM_CLASS] --> H[find_window_app]
  C --> H
  H --> F
  H --> E
  D --> I[公共 GTK4 图标加载器]
  E --> I
  F --> I
```

Files 展示当前位置的物理应用包，Launchpad 展示应用目录的有效应用包，Dock 还展示运行窗口。三者的入口集合可以不同；同一规范 ID 的名称、图标、身份规则来自公共库。用户包覆盖同 ID 系统包的索引优先级保持不变。

## 元数据与身份

- `id` 是稳定身份；规范 ID 为 `mapp:<id>`、`iapp:<id>` 或 `desktop:<id>`。显示名、图标文件名不充当主身份。
- `window_ids = ["screenshot", "dev.yimi.Screenshot"]` 可显式声明窗口别名。原生打包器写入短 app_id，AppImage 导入器保留源桌面文件的 `StartupWMClass`。
- `.desktop` 的 `StartupWMClass` 直接进入公共窗口别名。旧 `org.yimi.*` 应用包兼容短 app_id 和 `dev.yimi.*`，无需立即改写已安装的包。
- 窗口匹配优先级：完整规范 ID / 完整应用 ID → 显式窗口别名 → Yimi 原生短名 → desktop 文件短名 → 图标、显示名等兼容规则。同级结果歧义时不猜测归属。
- Files 不另写 Info.toml 解析器；无效应用包仍作为“损坏的应用”显示，索引不会将其作为可启动应用。入口不得为绝对路径或包含 `..`。

## 资源解析与显示

- 无扩展名图标先查找图片扩展名，再查原路径与 `Resources/icon.png`、`.DirIcon`、`icon.png`。检查文件头，拒绝将同名 ELF 文件当作图标。
- PNG/JPEG/GIF/WebP/ICO/XPM/SVG 的候选识别属于路径解析；实际图片完整性由公共 GTK4 加载器解码确认。损坏或缺失资源使用统一通用图标。
- 公共加载器先清空复用单元格，再装入图片或主题图标；加载失败不能残留上一项的图片。
- 文件图标版本使用路径、大小、mtime、inode、ctime。原位替换、符号链接目标更换以及保留 mtime 的替换均会失效缓存；这不是内容哈希承诺。

## 更新行为

- Dock 延续后台目录同步，约 3 秒检查应用列表、固定项和图标版本。
- Launchpad 打开时重载；可见时约 2 秒检查目录与图标版本，运行标记也经同一身份匹配函数关联。
- Files 浏览 Applications 或含应用包的目录时约 3 秒检查应用元数据和资源；变化后刷新，保留视图模式与仍存在的选中项目。任意目录仍可手动刷新。
- 这些是最终一致的界面刷新，不是跨进程原子快照；正在写入或安装中的不完整包可暂时显示回退图标。

## 回归与交付

`yimi-shell` 与 `yimi-apps` 当前各有一份 desktop-index。`scripts/check-app-catalog.sh` 对公共 Cargo.toml、lib.rs、GTK4 图标加载器以及 appimport 的导入契约逐字比较。相邻仓库存在时，两端安装器在写系统文件之前自动运行检查；单独检出一个仓库时需在集成环境补跑双仓检查。不能分别维护不同的解析规则。

```bash
bash scripts/check-app-catalog.sh
cargo test --manifest-path shell/Cargo.toml -p yimi-desktop-index -p yimi-shell-core -p yimi-shell -p yimi-launchpad
cargo test --manifest-path ../yimi-apps/apps/native/Cargo.toml -p yimi-desktop-index -p yimi-files
cargo test --manifest-path crates/appimport/Cargo.toml window_identity_tests
# 需要实际桌面连接，检查已安装应用的图标解码与原生窗口身份：
cargo run --manifest-path crates/desktop-index/Cargo.toml --features gtk4-icons --example audit-app-catalog
```

关键场景：同名可执行文件和图标、无扩展名与 .DirIcon、损坏/删除/替换资源、显式 WM_CLASS、原生短 app_id、别名歧义、同 ID 用户包优先。发布时需同时构建并更新 Files、Shell、Launchpad；AppImage 导入行为还需更新 installer，设置内集成的导入后端则随设置应用构建更新。源码通过不等于系统安装或桌面进程已更新。
