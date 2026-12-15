#!/usr/bin/env python3
"""用 Python 原版导出排序 golden 语料（ADR 0003 §测试清单 / S0003 §7）。

为什么要有这个脚本：排序的「标准答案」只能来自 Python 版本身。手写期望值等于把
我们对算法的理解当成基线，回归时两边一起错也发现不了。这里直接调用原版的
`CompiledDependencyData.build` 与 `Sorter.sort`，只把与排序无关的 GUI / 日志依赖换成桩：

- `PySide6.QtCore.QCoreApplication`：`do_topo_sort` 只在报错弹窗里用；
- `app.views.dialogue.show_warning`：同上，桩掉；
- `app.utils.files`：`metadata_structure` 只为 `subfolder_contains_candidate_path` 引入它，
  该函数与排序无关；
- `networkx`：只在检测到环后的提示路径里延迟导入，桩掉避免额外依赖。

依赖：`pip install msgspec loguru toposort`。

用法：
    python scripts/export-sort-golden.py [--rimsort ../RimSort] [--out crates/core/tests/fixtures/golden]
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
import types
from pathlib import Path

GENERATOR = "scripts/export-sort-golden.py"


def stub_modules() -> None:
    """在导入原版模块前，替换掉与排序无关的重依赖。"""
    files = types.ModuleType("app.utils.files")
    files.subfolder_contains_candidate_path = lambda *args, **kwargs: False
    sys.modules["app.utils.files"] = files

    qtcore = types.ModuleType("PySide6.QtCore")

    class _QCoreApplication:
        @staticmethod
        def translate(_context: str, text: str) -> str:
            return text

    qtcore.QCoreApplication = _QCoreApplication
    pyside = types.ModuleType("PySide6")
    pyside.QtCore = qtcore
    sys.modules["PySide6"] = pyside
    sys.modules["PySide6.QtCore"] = qtcore

    dialogue = types.ModuleType("app.views.dialogue")
    dialogue.show_warning = lambda **kwargs: None
    sys.modules["app.views.dialogue"] = dialogue

    networkx = types.ModuleType("networkx")

    class _DiGraph:
        def __init__(self, data=None):
            self.data = data or {}

    networkx.DiGraph = _DiGraph
    networkx.simple_cycles = lambda graph: []
    sys.modules["networkx"] = networkx


def load_rimsort(root: Path):
    if not (root / "app" / "controllers" / "sort_controller.py").is_file():
        raise SystemExit(f"找不到 Python 原版：{root}")
    sys.path.insert(0, str(root))
    stub_modules()
    from app.controllers.sort_controller import Sorter  # noqa: PLC0415
    from app.models.metadata.metadata_structure import (  # noqa: PLC0415
        AboutXmlMod,
        BaseRules,
        CaseInsensitiveSet,
        CaseInsensitiveStr,
        CompiledDependencyData,
        DependencyMod,
        Rules,
    )
    from app.utils.constants import SortMethod  # noqa: PLC0415

    return {
        "Sorter": Sorter,
        "AboutXmlMod": AboutXmlMod,
        "BaseRules": BaseRules,
        "CaseInsensitiveSet": CaseInsensitiveSet,
        "CaseInsensitiveStr": CaseInsensitiveStr,
        "CompiledDependencyData": CompiledDependencyData,
        "DependencyMod": DependencyMod,
        "Rules": Rules,
        "SortMethod": SortMethod,
    }


def mod(package_id: str, name: str, *, about=None, community=None, user=None) -> dict:
    return {
        "path": f"mods/{package_id}",
        "package_id": package_id,
        "name": name,
        "rules": {
            "about": about or {},
            "community": community or {},
            "user": user or {},
        },
    }


def dependencies(*items) -> list[dict]:
    """把 ("missing.pid", ["alt.pid"]) 这类简写转成依赖列表。"""
    result = []
    for item in items:
        if isinstance(item, str):
            result.append({"package_id": item, "alternative_ids": []})
        else:
            package_id, alternatives = item
            result.append({"package_id": package_id, "alternative_ids": list(alternatives)})
    return result


def build_about(api: dict, entry: dict):
    rules = entry["rules"]["about"]
    deps = {}
    for dependency in rules.get("dependencies", []):
        package_id = api["CaseInsensitiveStr"](dependency["package_id"])
        deps[package_id] = api["DependencyMod"](
            package_id=package_id,
            alternative_package_ids={
                api["CaseInsensitiveStr"](alternative)
                for alternative in dependency.get("alternative_ids", [])
            },
        )
    return api["BaseRules"](
        load_after=api["CaseInsensitiveSet"](rules.get("load_after", [])),
        load_before=api["CaseInsensitiveSet"](rules.get("load_before", [])),
        incompatible_with=api["CaseInsensitiveSet"](rules.get("incompatible_with", [])),
        dependencies=deps,
    )


def build_external(api: dict, rules: dict):
    return api["Rules"](
        load_after=api["CaseInsensitiveSet"](rules.get("load_after", [])),
        load_before=api["CaseInsensitiveSet"](rules.get("load_before", [])),
        load_first=bool(rules.get("load_top", False)),
        load_last=bool(rules.get("load_bottom", False)),
    )


def build_mod(api: dict, entry: dict):
    rules = entry["rules"]
    return api["AboutXmlMod"](
        name=entry["name"],
        package_id=api["CaseInsensitiveStr"](entry["package_id"]),
        about_rules=build_about(api, entry),
        community_rules=build_external(api, rules.get("community", {})),
        user_rules=build_external(api, rules.get("user", {})),
    )


def run_case(api: dict, case: dict) -> tuple[bool, list[str]]:
    mods = {entry["path"]: build_mod(api, entry) for entry in case["mods"]}
    options = case["options"]
    compiled = api["CompiledDependencyData"].build(
        mods,
        options["use_moddependencies_as_load_these_before"],
        options["use_alternative_package_ids"],
    )
    sorter = api["Sorter"](
        api["SortMethod"](case["algorithm_name"].capitalize()),
        compiled,
        mods,
        set(case["active"]),
    )
    return sorter.sort()


def baseline_commit(root: Path) -> str:
    try:
        result = subprocess.run(
            ["git", "-C", str(root), "rev-parse", "--short", "HEAD"],
            capture_output=True,
            text=True,
            check=True,
        )
    except (OSError, subprocess.CalledProcessError):
        return "unknown"
    return result.stdout.strip()


def basic_cases() -> list[dict]:
    return [
        {
            "name": "basic-chain",
            "mods": [
                mod("a.mod", "A", about={"load_after": ["d.mod", "e.mod"]}),
                mod("b.mod", "B"),
                mod("c.mod", "C"),
                mod("d.mod", "D", about={"load_after": ["e.mod"]}),
                mod("e.mod", "E"),
            ],
        },
        {
            "name": "tier-zero",
            "mods": [
                mod("zetrith.prepatcher", "Prepatcher"),
                mod("brrainz.harmony", "Harmony"),
                mod("ludeon.rimworld", "RimWorld"),
                mod("m1.mod", "M1", about={"load_after": ["brrainz.harmony"]}),
                mod("m2.mod", "M2"),
                mod("m3.mod", "M3", about={"load_after": ["m1.mod"]}),
            ],
        },
        {
            "name": "tier-one",
            "mods": [
                mod("brrainz.harmony", "Harmony", community={"load_top": True}),
                mod("unlimitedhugs.hugslib", "HugSLib"),
                mod("t1.mod", "Alpha LoadTop", community={"load_top": True}),
                mod("t2.mod", "Beta", about={"load_after": ["t1.mod"]}),
            ],
        },
        {
            "name": "tier-three",
            "mods": [
                mod("x.mod", "Alpha"),
                mod("y.mod", "Bravo", about={"load_after": ["z.mod"]}),
                mod("z.mod", "Charlie", community={"load_bottom": True}),
                mod("w.mod", "Delta", community={"load_bottom": True}),
            ],
        },
        {
            "name": "rules-merge",
            "mods": [
                mod(
                    "a.mod",
                    "A",
                    about={"load_after": ["b.mod"]},
                    community={"load_after": ["c.mod"], "load_top": True},
                    user={"load_before": ["d.mod"]},
                ),
                mod("b.mod", "B"),
                mod("c.mod", "C"),
                mod("d.mod", "D"),
            ],
        },
        {
            "name": "inferred-dependencies",
            "options": {"use_moddependencies_as_load_these_before": True},
            "mods": [
                mod("a.mod", "A", about={"dependencies": dependencies("b.mod")}),
                mod("b.mod", "B"),
                mod("c.mod", "C", about={"dependencies": dependencies("d.mod")}),
                mod("d.mod", "D", about={"load_after": ["c.mod"]}),
                mod(
                    "unlimitedhugs.hugslib",
                    "HugSLib",
                    about={"dependencies": dependencies("g.mod")},
                ),
                mod("g.mod", "G"),
                mod("h.mod", "H"),
            ],
        },
        {
            "name": "alternative-ids",
            "options": {"use_moddependencies_as_load_these_before": True},
            "mods": [
                mod(
                    "a.mod",
                    "A",
                    about={"dependencies": dependencies(("missing.pid", ["alt.mod"]))},
                ),
                mod("alt.mod", "Alternative"),
                mod("b.mod", "B"),
            ],
        },
        {
            "name": "missing-dependency",
            "mods": [
                mod("a.mod", "A", about={"dependencies": dependencies("absent.mod")}),
                mod("b.mod", "B"),
            ],
        },
        {
            "name": "same-name",
            "mods": [
                mod("dup.a", "Same Mod"),
                mod("dup.b", "Same Mod"),
                mod("other.mod", "Other"),
            ],
            "tie_groups": [["dup.a", "dup.b"]],
        },
        {
            "name": "load-top-and-bottom",
            "mods": [
                mod("both.mod", "Both", community={"load_top": True, "load_bottom": True}),
                mod("x.mod", "X"),
                mod("y.mod", "Y", about={"load_after": ["both.mod"]}),
            ],
        },
        {
            "name": "case-insensitive-ids",
            "mods": [
                mod("A.Mod", "Alpha"),
                mod("b.mod", "Beta", about={"load_after": ["A.MOD"]}),
                mod("c.mod", "Gamma", about={"load_after": ["a.mod"]}),
            ],
        },
    ]


def mixed_large_case() -> dict:
    mods = [
        mod("zetrith.prepatcher", "Prepatcher"),
        mod("brrainz.harmony", "Harmony"),
        mod("ludeon.rimworld", "RimWorld"),
        mod("ludeon.rimworld.royalty", "Royalty"),
        mod("unlimitedhugs.hugslib", "HugSLib"),
        mod("adaptive.storage.framework", "Adaptive Storage"),
        mod("vanillaexpanded.backgrounds", "VE Backgrounds"),
        mod("bottom.a", "Zulu Bottom", community={"load_bottom": True}),
        mod("bottom.b", "Yankee Bottom", community={"load_bottom": True}),
        mod("top.a", "Aardvark Top", community={"load_top": True}),
    ]
    # 40 个普通模组：按索引向后建边，保证无环；每 7 个挂一条未安装依赖。
    for index in range(40):
        about = {}
        if index >= 3:
            about["load_after"] = [f"plain.{index - 3:02d}"]
        if index % 7 == 0:
            about["dependencies"] = dependencies(f"absent.{index:02d}")
        mods.append(mod(f"plain.{index:02d}", f"Plain Mod {index:02d}", about=about))
    return {
        "name": "mixed-large",
        "options": {"use_moddependencies_as_load_these_before": True},
        "mods": mods,
    }


def cycle_cases() -> list[dict]:
    return [
        {
            "name": "cycle-two",
            "mods": [
                mod("cyc.a", "Cycle A", about={"load_after": ["cyc.b"]}),
                mod("cyc.b", "Cycle B", about={"load_after": ["cyc.a"]}),
                mod("free.mod", "Free"),
            ],
            "expect_error": "cycle",
        },
        {
            "name": "cycle-three",
            "mods": [
                mod("cyc.a", "Cycle A", about={"load_after": ["cyc.b"]}),
                mod("cyc.b", "Cycle B", about={"load_after": ["cyc.c"]}),
                mod("cyc.c", "Cycle C", about={"load_after": ["cyc.a"]}),
            ],
            "expect_error": "cycle",
        },
        {
            "name": "cycle-disjoint",
            "mods": [
                mod("cyc.a", "Cycle A", about={"load_after": ["cyc.b"]}),
                mod("cyc.b", "Cycle B", about={"load_after": ["cyc.a"]}),
                mod("cyc.c", "Cycle C", about={"load_after": ["cyc.d"]}),
                mod("cyc.d", "Cycle D", about={"load_after": ["cyc.c"]}),
            ],
            "expect_error": "cycle",
        },
    ]


def random_cases(count: int = 12, seed: int = 20261215) -> list[dict]:
    """确定性随机 DAG：名称唯一、边只指向更早的模组，保证无环。"""
    import random  # noqa: PLC0415

    rng = random.Random(seed)
    cases = []
    for case_index in range(count):
        size = rng.randint(25, 60)
        mods = []
        for index in range(size):
            package_id = f"rand{case_index:02d}.{index:03d}"
            about = {}
            if index > 0 and rng.random() < 0.55:
                targets = sorted({rng.randrange(index) for _ in range(rng.randint(1, 3))})
                about["load_after"] = [f"rand{case_index:02d}.{target:03d}" for target in targets]
            if index > 0 and rng.random() < 0.25:
                about.setdefault("dependencies", []).append(
                    {
                        "package_id": f"rand{case_index:02d}.{rng.randrange(index):03d}",
                        "alternative_ids": [],
                    }
                )
            if rng.random() < 0.04:
                about.setdefault("dependencies", []).append(
                    {"package_id": f"absent{case_index:02d}.{index:03d}", "alternative_ids": []}
                )
            community = {}
            if rng.random() < 0.05:
                community["load_top"] = True
            if rng.random() < 0.05:
                community["load_bottom"] = True
            mods.append(
                mod(package_id, f"Random {case_index:02d}-{index:03d}", about=about, community=community)
            )
        cases.append(
            {
                "name": f"random-{case_index:02d}",
                "mods": mods,
                "options": {
                    "use_moddependencies_as_load_these_before": rng.random() < 0.5,
                    "use_alternative_package_ids": True,
                },
            }
        )
    return cases


def main() -> int:
    parser = argparse.ArgumentParser(description="导出排序 golden 语料")
    parser.add_argument(
        "--rimsort",
        type=Path,
        default=Path(__file__).resolve().parent.parent.parent / "RimSort",
        help="Python 原版仓库路径（默认 ../RimSort）",
    )
    parser.add_argument(
        "--out",
        type=Path,
        default=Path("crates/core/tests/fixtures/golden"),
        help="语料输出目录",
    )
    args = parser.parse_args()

    root = args.rimsort.resolve()
    api = load_rimsort(root)
    commit = baseline_commit(root)
    python_version = f"{sys.version_info.major}.{sys.version_info.minor}.{sys.version_info.micro}"

    cases = basic_cases() + [mixed_large_case()] + random_cases() + cycle_cases()
    out_dir = args.out if args.out.is_absolute() else Path.cwd() / args.out
    out_dir.mkdir(parents=True, exist_ok=True)

    written = 0
    for case in cases:
        algorithms = ["topological"] if case.get("expect_error") else ["topological", "alphabetical"]
        for algorithm in algorithms:
            payload = {
                "name": case["name"],
                "algorithm": algorithm,
                "options": {
                    "use_moddependencies_as_load_these_before": case.get("options", {}).get(
                        "use_moddependencies_as_load_these_before", False
                    ),
                    "use_alternative_package_ids": case.get("options", {}).get(
                        "use_alternative_package_ids", True
                    ),
                },
                "mods": case["mods"],
                "active": [entry["path"] for entry in case["mods"]],
                "expected": [],
                "tie_groups": case.get("tie_groups", []),
                "expect_error": case.get("expect_error"),
                "python_version": python_version,
                "generated_by": GENERATOR,
                "baseline_commit": commit,
            }
            run = dict(payload)
            run["algorithm_name"] = algorithm
            ok, order = run_case(api, run)
            if case.get("expect_error") == "cycle":
                if ok:
                    raise SystemExit(f"{case['name']} 期望成环，Python 版却排成功")
            else:
                if not ok:
                    raise SystemExit(f"{case['name']} 排序失败，但语料预期成功")
                payload["expected"] = order

            suffix = "topo" if algorithm == "topological" else "alpha"
            target = out_dir / f"{case['name']}-{suffix}.json"
            target.write_text(
                json.dumps(payload, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
            )
            written += 1

    print(f"已导出 {written} 份语料到 {out_dir}（Python {python_version} / RimSort {commit}）")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())