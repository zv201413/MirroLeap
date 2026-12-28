# <img src="src-tauri/icons/128x128.png" width="44" height="44" alt="MirroLeap 客户端图标"> MirroLeap

把安卓、iPhone 和 iPad 的画面投到 Windows 或 Linux。Windows 投屏时可以用画笔、聚光灯和放大镜。

**[下载 Windows 版](https://github.com/slobys/MirroLeap/releases/latest)** · Windows 10/11（64 位）

下载文件名以 `Portable.zip` 结尾的免安装版，解压后双击 `Run-MirroLeap.cmd`。

## 安卓投屏

- **USB**。手机开启「USB 调试」，插线后在手机上确认授权。
- **扫码**。手机和电脑连同一个网络。电脑点「Android 扫码投屏」，在 Android 11 或以上版本的「开发者选项 → 无线调试 → 使用二维码配对设备」中扫描。连上后自动开始投屏。
- **手动 Wi-Fi**。手机开启「无线调试」，电脑点「无线连接 / 配对设备」。

通过 USB 或手动 Wi-Fi 连好后，在电脑上选中手机，点「开始投屏」。

## iPhone / iPad 投屏

### Linux

让手机和电脑加入同一局域网。打开软件，首页上方会自动显示「iPhone / iPad 扫码投屏」二维码，无需打开二级菜单。用相机扫码并打开 Safari，然后在手机的「控制中心 → 屏幕镜像」选择页面显示的 MirroLeap 接收器。电脑有多个网络地址时，可在二维码旁选择手机所在的局域网地址。接收器不再强制要求验证码。iOS 不允许 Safari 网页自动启动全屏镜像，选择接收器仍需在手机上完成。

Ubuntu 使用系统的 `uxplay`、`avahi-daemon`、`gstreamer1.0-plugins-bad` 和 `gstreamer1.0-libav`。Linux `.deb` 会向包管理器推荐这些组件。

Linux 本地改造版不在启动时提示下载上游 Windows 更新包。手动检查更新仅用于查看上游版本说明；需要更新时合并源码并重新打包，以保留 Linux 扫码投屏和文件传输。上游 EXE、MSI 和 Windows ZIP 不适用于本安装。

Android 的 scrcpy 核心也不在启动时弹出更新提示；可在设置中手动下载核心组件。scrcpy 更新只影响 Android 投屏，使用 iPhone / iPad 无需因此更新。

### Windows

- **USB**。插线并解锁，弹出提示时点「信任」，然后在电脑上点「USB投屏」。
- **Wi-Fi**。设备和电脑连同一个网络。电脑点「启动 iOS 投屏」，iPhone 或 iPad 打开「控制中心 → 屏幕镜像」，选电脑上显示的名称。

### 首次连接提示安装组件

- **USB**。按提示安装 Apple Devices 或 USB 驱动。装好驱动后重新插一次数据线。
- **Wi-Fi**。先点「安装 iOS 接收器」，装好后再点「启动 iOS 投屏」。

## 其他下载和帮助

- **下载文件示例（v5.4.2）**。免安装版 `MirroLeap_5.4.2_x64_Portable.zip`，EXE 安装版 `MirroLeap_5.4.2_x64-setup.exe`，MSI 安装版 `MirroLeap_5.4.2_x64_en-US.msi`。 [版本列表](https://github.com/slobys/MirroLeap/releases)
- **打开软件**。需要 WebView2。安卓投屏提示缺少 scrcpy 时，按软件提示下载。 [安装恢复指南](INSTALL_RECOVERY_CN.md)
- **画质和录屏**。安卓首页的「分辨率」包含旧版「场景预设」。scrcpy 原始录像记录安卓设备画面。 [画笔和演示工具](IMMERSIVE_CONTROLS_CN.md)
- **日志和连接问题**。在「设置 → 工具与日志」查看日志。 [安全与隐私说明](SECURITY_CN.md) · [iPhone / iPad 投屏排查和组件说明](IOS_AIRPLAY_CN.md)

MirroLeap 由 slobys 维护，基于 scrcpy-gui，安卓投屏采用 Genymobile/scrcpy。 [原始项目](https://github.com/kil0bit-kb/scrcpy-gui) · [投屏核心](https://github.com/Genymobile/scrcpy) · [项目迁移说明](MIGRATION_CN.md) · [MIT 许可证](LICENSE)
