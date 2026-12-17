riman 便携版（Windows）
=========================

1. 启动
   双击 riman-desktop.exe。首次启动若检测到旧版数据目录（%USERPROFILE%\.rimsort-rs 或
   %LOCALAPPDATA%\RimSort），会显示迁移向导：可选择「完整迁移」或「仅迁移配置」把旧数据
   只读复制到新数据根，也可以选择「全新开始」（旧目录不会被删除）。迁移不会修改或删除旧目录。

2. 数据放在哪里
   便携版不会把配置写在解压目录里，默认使用用户主目录下的统一数据根：
     %USERPROFILE%\.riman
   设置、模组列表、数据库、备份与实例工作空间都在这里。
   想继续使用旧目录而不迁移，或隔离试用，先设一个环境变量再启动：
     set RIMAN_HOME=C:\Users\<用户名>\.rimsort-rs
     riman-desktop.exe
   （旧版 Python 数据目录 %LOCALAPPDATA%\RimSort 也可作为 RIMAN_HOME 的值。）
   设置 RIMAN_HOME 会跳过旧目录探测与迁移向导。

3. 卸载
   删除本目录即可。若要连配置一起清掉，再删除 %USERPROFILE%\.riman
   （旧目录 %USERPROFILE%\.rimsort-rs 与 %LOCALAPPDATA%\RimSort 如仍存在需自行处理）。

4. 运行时依赖
   WebView2 在 Windows 10/11 上系统自带；缺失时程序会提示下载安装，便携版不内置。

5. 许可证与源码
   GPL-3.0，全文见同目录 LICENSE.txt；构建方式与源码见项目仓库的 README.md。