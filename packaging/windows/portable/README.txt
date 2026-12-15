RimSort 便携版（Windows）
=========================

1. 启动
   双击 RimSort.exe。首次启动会自动探测 RimWorld 安装目录与 Steam 模组目录，
   探测不对时在设置里手动指定即可。

2. 数据放在哪里
   便携版不会把配置写在解压目录里，而是与安装版、Python 版共用同一个数据根：
     %APPDATA%\RimSort
   想隔离试用（不影响现有配置），先设一个环境变量再启动：
     set RIMSORT_HOME=D:\rimsort-test
     RimSort.exe

3. 卸载
   删除本目录即可。若要连配置一起清掉，再删除 %APPDATA%\RimSort
   与 %LOCALAPPDATA%\RimSort\Logs。

4. 运行时依赖
   WebView2 在 Windows 10/11 上系统自带；缺失时程序会提示下载安装，便携版不内置。

5. 许可证与源码
   GPL-3.0，全文见同目录 LICENSE.txt；构建方式与源码见项目仓库的 README.md。