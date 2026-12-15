# RimSort 云原生 / 容器开发基础镜像。
#
# 固定 Node 22（Vite 7 与前端工具链要求现代 Node），预装 Tauri 2 在 Linux 上
# 需要的 webkit2gtk 等系统库；Rust 工具链由 rust-toolchain.toml 在首次 cargo
# 调用时自动安装，不在这里烘焙，避免每次升级工具链都要重建镜像。
FROM node:22-bookworm

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        openssh-server \
        ca-certificates \
        curl \
        git \
        build-essential \
        pkg-config \
        libwebkit2gtk-4.1-dev \
        libayatana-appindicator3-dev \
        librsvg2-dev \
        patchelf \
        libxdo-dev \
        libssl-dev \
        file \
    && rm -rf /var/lib/apt/lists/*