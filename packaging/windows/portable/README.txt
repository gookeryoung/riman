RimSort 便携版（Windows）
=========================

1. 启动
   双击 rimsort-desktop.exe。数据目录与 Python 版共用（见下）：机器上已有 Python 版
   实例配置时直接沿用其实例与模组列表。0.1.0 还没有首次启动的 RimWorld 目录自动探测，
   全新机器需先在 %LOCALAPPDATA%\RimSort\settings.json 的 instances 里填好路径。

2. 数据放在哪里
   便携版不会把配置写在解压目录里，而是与安装版、Python 版共用同一个数据根：
     %LOCALAPPDATA%\RimSort
   想隔离试用（不影响现有配置），先设一个环境变量再启动：
     set RIMSORT_HOME=D:\rimsort-test
     rimsort-desktop.exe

3. 卸载
   删除本目录即可。若要连配置一起清掉，再删除 %LOCALAPPDATA%\RimSort
   （日志也在它下面的 Logs 目录）。

4. 运行时依赖
   WebView2 在 Windows 10/11 上系统自带；缺失时程序会提示下载安装，便携版不内置。

5. 许可证与源码
   GPL-3.0，全文见同目录 LICENSE.txt；构建方式与源码见项目仓库的 README.md。