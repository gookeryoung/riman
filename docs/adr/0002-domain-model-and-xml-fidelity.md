# ADR 0002: 领域模型、About.xml 解析与 ModsConfig 写回保真

Status: Implemented（2026-12-15，P0–P2 全部落地）
Date: 2026-12-15
Related: `docs/specs/0003-sorting-contract.md`、ADR 0003、ADR 0008；Python 原版 `app/models/metadata/metadata_structure.py`、`app/models/metadata/metadata_factory.py`、`app/utils/xml.py`

## 背景

RimWorld 只认两个契约：`Config/ModsConfig.xml`（启用列表与顺序）和每个模组的 `About/About.xml`（元数据与规则）。
Python 版把两者都转成「字典树」再映射到 dataclass：

- `app/utils/xml.py:13` 的 `etree_to_dict` 把 XML 变成 `{tag: {...}}`，解析失败时回退 BeautifulSoup；
- `app/models/metadata/metadata_factory.py:138` 的 `match_version` 用正则匹配 `v1.5` / `1.5` 形式的 `ByVersion` 键；
- `app/models/metadata/metadata_structure.py:68` 的 `CaseInsensitiveStr` 保证 packageId 比较不区分大小写；
- `app/models/metadata/metadata_factory.py:121` 的 `write_mods_config` 用 `minidom` 重新序列化整份文件。

这套实现有三个必须继承的性质：**大小写不敏感**、**版本化字段覆盖**、**无效模组不丢弃**。
同时有一个必须改进的点：Python 版每次写回都重排整份 XML（缩进、声明、元素顺序），
对用户来说是不可见的 diff 噪声，也让「只改顺序」的操作有额外风险。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | packageId 表示 | `PackageId` newtype：内部规范化为小写（比较键）+ 保留首次解析到的原文（About 展示与未编辑 round-trip 用） | 游戏侧按不区分大小写匹配；ModsConfig 改写列表时改用小写键写回（见 D4） | 写回统一用原文：RimWorld 1.7 的 `ModsConfig.SetActive` 用小写做大小写敏感判重，会追加重复的本体 / DLC | `crates/core/src/mods/package_id.rs` |
| D2 | XML 读取 | `quick-xml` 事件流构建轻量通用树 `XmlNode`，再映射到强类型结构 | 一次实现同时服务 About.xml / ModsConfig / ModIdsToFix；未知字段可保留 | ① serde derive 直接映射：About.xml 的异构 `ByVersion` 与 `li` 列表会导致 schema 爆炸；② `roxmltree`：只读够用但还要另一个 crate 写 XML，依赖翻倍 | `crates/core/src/xml/mod.rs` |
| D3 | XML 写入 | `quick-xml` Writer 手写序列化，输出 UTF-8（无 BOM）、LF、两空格缩进、显式 XML 声明 | 与 Python 版输出语义一致，且可控 | 复用通用树反射写回：属性顺序与空元素形式不可控 | `crates/core/src/xml/write.rs` |
| D4 | ModsConfig 写回策略 | 读入时保留 `activeMods` 的原始条目文本与顺序；未编辑的「读入→写回」逐字不变，只对增删改的条目规范化；经 `set_active_mods` / `set_known_expansions` 改写列表时条目统一写规范小写 packageId（与 RimWorld 保存格式及 Python `CaseInsensitiveStr` 一致） | H8：未编辑写回不产生大小写或空白 diff；游戏 `ModsConfig.SetActive` 用大小写敏感的 `Contains` 判重，混合大小写会被游戏再追加一份小写本体 / DLC 并触发 `Page_ModsConfig` 重复键异常 | 全量保留原文写回：触发重复 DLC；全量规范化读入：未编辑写回破坏字节保真 | `crates/core/src/mods/mods_config.rs` |
| D5 | 未知字段 | 保留在 `XmlNode` 里随模型携带，写回时按原位置输出；未知字段不导致解析失败 | 游戏版本升级会加字段，硬失败等于把用户挡在门外 | 忽略未知字段：下次写回即丢失，属于静默数据破坏 | `crates/core/src/xml/mod.rs` |
| D6 | ByVersion 解析 | 设 `prefer_versioned=true` 时按 `v<major>.<minor>` 与 `<major>.<minor>` 两种键匹配，命中即覆盖基础字段；关闭时忽略版本分支 | 复刻 `metadata_factory.py:138` 的行为 | 合并（叠加）版本分支：与游戏语义不符，会让 `loadAfter` 凭空变多 | `crates/core/src/mods/about.rs` |
| D7 | 无效模组 | `valid=false` + `InvalidReason` 枚举（缺 About.xml / XML 损坏 / 缺 packageId / 名称缺失），条目保留在列表 | 用户需要看到「为什么这个 mod 不生效」 | 静默丢弃：与游戏行为不一致，用户无法排查 | `crates/core/src/mods/model.rs` |
| D8 | 扫描策略 | 只读 `About/About.xml`、`About/PublishedFileId.txt`、`About/Preview.png`；并行遍历（`rayon`），以 `(path, mtime)` 为缓存键 | 2000 模组下 I/O 是主成本（H3） | 递归读全目录：读到 `Textures/` 会慢一个数量级 | `crates/core/src/mods/scan.rs` |
| D9 | 编码与损坏处理 | 读取时容忍 BOM 与 CRLF；XML 损坏返回 `Err(ParseError{path, line})`，不 panic，不中断整批扫描 | 真实用户目录里存在半损坏 mod | `unwrap` 后整批失败：一个坏 mod 毁掉整次扫描 | `crates/core/src/xml/read.rs` |

## 不变量

- **I1 写回保真**：读取 → 未修改 → 写回，语义等价且未编辑条目逐字不变（H8）；改写列表时 `activeMods` 条目写规范小写 packageId。
- **I2 大小写不敏感**：任何 packageId 的比较、去重、查表都走规范化键，禁止直接比较原文。
- **I3 无效不丢**：任何被识别为无效的模组仍以 `valid=false` 出现在结果里，并带原因。
- **I4 扫描只读**：扫描过程不创建、不修改、不删除任何文件。

## 方案

### 数据模型（核心类型）

| 类型 | 关键字段 | 说明 |
|---|---|---|
| `PackageId` | `key: String`（小写）、`raw: String` | 比较用 `key`，写回用 `raw` |
| `ModsConfig` | `version: String`、`active_mods: Vec<ModEntry>`、`known_expansions: Vec<ModEntry>`、`extra: XmlNode` | `ModEntry` 保留原始文本 |
| `AboutXml` | `package_id`、`name`、`authors`、`mod_version`、`supported_versions`、`url`、`descriptions`、`rules`、`dependencies`、`extra` | `rules` 与 `dependencies` 由子结构承载 |
| `Rules` | `load_after`、`load_before`、`incompatible_with`、`load_top`、`load_bottom`、`dependencies` | 三个来源合并见 ADR 0003 |
| `ModType` | `Local` / `SteamWorkshop` / `SteamCmd` / `Ludeon` / `Git` / `Unknown` | 与 Python 版枚举同名 |
| `ListedMod` | `path`、`about: Option<AboutXml>`、`valid`、`mod_type`、`published_file_id` | 列表展示所需最小集 |

### 解析规则

1. 读取文件：按 BOM 判定编码，统一转 UTF-8；解析失败记录 `line/column`。
2. 构建 `XmlNode`：保留元素顺序、属性、文本；重复子元素折叠为有序列表。
3. 映射 About：基础字段 → 版本分支覆盖 → 规则字段（`loadAfter/loadBefore/incompatibleWith` 的 `li` 列表）→ 依赖（`modDependencies`，含 `alternativePackageIds`）。
4. `packageId` 缺失或空 → `missing.packageid`（与 Python 版常量一致）并标无效。

### 兼容与迁移

- 只读兼容旧目录；首次写回前备份到 `backups/settings/`（ADR 0008）。
- 写回采用「临时文件 + 原子 rename」，失败保留原文件（H9）。
- 与 Python 版的差异仅允许出现在空白与 XML 声明形式；语义（顺序、条目、字段）必须一致。

### 边界与例外

- `About.xml` 内含非法控制字符：剥离后解析，记录 warning，不判无效。
- 同一目录同时存在 `About.xml` 与 `About/About.xml`：以 `About/About.xml` 为准。
- 超长描述（> 1 MB）：截断到 256 KB 供 UI 展示，原文不落库。

## 测试清单

- 单测：`PackageId` 规范化与相等、ByVersion 命中/未命中、缺字段、未知字段保留。
- Round-trip：`mods_config_roundtrip`（读取→写回→再读取，逐字比较未编辑条目）。
- Fixture：正常 mod、缺 About、损坏 XML、BOM、CRLF、非 ASCII 名称、`modDependencies` 带 `alternativePackageIds`。
- 性能：2000 个 fixture 目录扫描 ≤ 2 s（H3），在 release 下跑。
- 手动：用真实 RimWorld 目录跑一次扫描 + 写回，游戏能正常读到顺序。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | `PackageId`、`XmlNode`、About.xml 读取、扫描、无效原因 | 低 |
| **P1** | ModsConfig 读写 + round-trip 语料 | 中（保真） |
| **P2** | 大文件截断、损坏容错、性能达标 | 低 |

## 后果

- **正向**：XML 读写集中在一处，sorted 写回不再产生噪声 diff；无效模组可解释。
- **负向**：自建 `XmlNode` 比 serde derive 多一层映射代码；需要维护 fixture 语料。
- **风险与缓解**：`quick-xml` 对不规范 XML 的容错不如 BeautifulSoup；P1 加「坏样本回归集」，遇到新坏法就补一条 fixture。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/core/src/mods/model.rs`、`crates/core/src/mods/package_id.rs`、`crates/core/src/mods/about.rs`、`crates/core/src/xml/mod.rs` | `crates/core/tests/mods_parse.rs` | `e918eaf` |
| P1 | 已落地 | `crates/core/src/mods/mods_config.rs`、`crates/core/src/xml/write.rs` | `crates/core/tests/mods_config_roundtrip.rs` | `e918eaf` |
| P2 | 已落地 | `crates/core/src/mods/scan.rs`、`crates/core/src/mods/about.rs` | `crates/core/tests/scan_perf.rs`、`crates/core/tests/mods_parse.rs` | `e918eaf` |

## 交接（会话结束更新）

- 当前阶段：P0–P2 全部落地，`make check` 通过
- 已完成：

| 链路 | 落地内容 |
|---|---|
| 读取 | `XmlNode` 由 quick-xml 事件流构建：保留元素顺序、属性、文本与未知字段；BOM / UTF-16 / CRLF / 非法控制字符容错（D2 / D5 / D9） |
| 映射 | About 基础字段 → `*ByVersion` 非叠加覆盖（`v1.5`、`1.5`、`v1.5.x` 前缀）→ 规则与依赖；`forceLoad*` 始终追加（D6） |
| 扫描 | rayon 并行；只读 `About/`；本地根目录再分 Git / SteamCMD / Local；`ModScanner` 以 `(path, mtime)` + 参数指纹缓存（D8） |
| 写回 | `ModsConfig` 保留每个 `<li>` 原文与未知字段；只重建被编辑的条目；两空格缩进、LF、无 BOM；原子写 + 首次写回备份（D3 / D4 / H9） |
| 比较 | `PackageId` 的 `PartialEq` / `Hash` / `Ord` 只看规范化键，`raw` 只用于展示与写回（D1 / I2） |

- 与决策文字的差异（评审时确认）：

| 差异 | 原因 |
|---|---|
| `mods::Rules` 只承载 `loadAfter / loadBefore / incompatibleWith / modDependencies`；`loadTop / loadBottom` 在合并层 `sort::compile::EffectiveRules`（命名同 S0003 的 `load_first / load_last`） | About.xml 本身不产生 loadTop/loadBottom（Python 版同口径）；合并语义属 ADR 0003 |
| 名称缺失不判无效：About 缺 `<name>` 回退为 packageId | 官方 DLC 的 About.xml 没有 `<name>`，判无效会把 DLC 标红；`InvalidReason::MissingName` 留给场景 `.rsc` 解析 |

- 下一步：场景模组（`.rsc`）解析、`About/Preview.png` 的按需读取；把 `ModsConfig::write_to_with_backup` 的备份目录接到数据目录的 `backups/`（现在由调用方传入）
- 已知坑：`ModsConfig.xml` 可能带 BOM、CRLF、大小写混写的 `<li>`；round-trip 语料已覆盖，遇到新坏法补一条 fixture；RimWorld 1.7 的 `ModsConfig` 按小写做大小写敏感判重，改写 `activeMods` 必须写全小写