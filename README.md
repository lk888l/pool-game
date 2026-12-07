# 中式台球仿真框架

这个 Rust 工作区提供可独立运行的台球仿真、练习会话和 Windows 3D 桌面游戏。第一个模式使用一颗白球和一颗目标球，可以重复试打正碰、切球和碰库。游戏与无窗口回归测试共用球桌、击球命令、Rapier 求解器和规则接口。

## 启动与操作

使用 Rust 1.97.1 或更高版本及 Windows MSVC 工具链。在仓库根目录执行以下命令。首次构建会编译 Bevy 渲染器。

```sh
cargo run --release
```

也可以向程序传入内容清单的路径，例如 `cargo run --release -- assets/catalog.ron`。省略参数时，程序依次在当前目录、可执行文件所在目录和源码开发目录查找 `assets/catalog.ron`。将构建好的 EXE 和整份 `assets` 目录放在一起即可分发。

| 操作 | 输入 |
| --- | --- |
| 瞄准，调整视角高度 | 左右、前后移动鼠标 |
| 中心击球 | 按住 `S`，鼠标向后拉，再向前推到触球。前推速度决定出球速度。松开 `S` 可取消未完成的运杆 |
| 切换杆后与俯视观察 | `O` |
| 载入正碰、切球、碰库 | `1`、`2`、`3` |
| 切换清单中的上一个、下一个练习 | `[`、`]` |
| 复位当前球形 | `R`，球在运动中也能复位 |
| 查看操作、释放或重新捕获鼠标 | 按住 `H` 查看帮助，`Esc` 释放，单击窗口重新捕获 |

两球停稳后可继续从当前位置击球。入袋后其余球仍会完成运动，按 `R` 可重新练习。

## 训练室与球桌美术

桌面程序用 `assets/table-visuals.ron` 按球桌 ID 选取桌体 GLB。模型原点在桌心正下方的地面，单位为米，X 沿长边、Y 向上。清单中的 `reference_m` 顺序为台面内长、台呢离地高度、内宽。新球桌 ID 可先用默认支架试打，待桌体完成后再登记模型。单独传入的练习清单也可以使用随程序分发的美术资源。

这张训练台的外形参考乔氏 Q8 金腿。厂方标注内沿 2.540 × 1.260 m，本项目按既有 2.540 × 1.270 m 内沿定制外壳。GLB 包含围板、钻石形桌腿和调平脚。台呢裁口、包布库鼻和皮口由桌面层沿 `TableSpec::geometry()` 生成，皮口下方有内衬和下沉袋腔。更换桌体时，模型要给六个袋腔留出空间。[乔氏 Q8 产品资料](https://www.joybilliard.com/billiards-table/chinese-eight-ball-billiards-table.html)

可在 Blender 中直接打开 `art/q8-cabinet.blend` 和 `art/training-luminaire.blend`。要从参数源重建两份模型与发布用 GLB，使用 Blender 4.5 LTS 运行 `blender --background --factory-startup --python art/build_models.py`。美术编辑时保留桌体的地面原点和灯具的发光面中心原点。灯具两条扩散罩的长轴沿 X，位置与桌面层中的两条矩形光源对应；另一盏聚光灯负责产生桌区阴影。杆后与俯视使用相同的曝光和灯光。

台呢的颜色、细法线和粗糙度贴图按 96 mm 尺度平铺。木沿纹理沿每条库边的长轴，袋口皮革沿翻边铺设。贴图和各级 mip 随包发布在 `assets/materials`，运行时采用三线性和各向异性过滤。要重烘原始贴图，在安装了 NumPy、SciPy、zstandard 的 Python 环境中运行 `python art/materials/bake.py`。

训练室的反射贴图位于 `assets/studio`，可用 `python art/bake_studio_probe.py` 重烘。漫反射立方图表示墙面回光，镜面立方图按粗糙度预过滤，用于树脂球和金属等表面。清单中的 `feet_xz_m` 对应调平脚在模型空间的接地点。桌面层还在入袋事实发生后播放约 0.21 秒的落袋动作，击球报告使用实际越过捕获线的物理步。

## 模块与固定步

| 包 | 使用方与边界 |
| --- | --- |
| `billiards-domain` | 普通 Rust 数据和内容加载器。它校验配置，并从台面规格生成可见库边、碰撞轮廓和袋口判定线 |
| `billiards-sim` | 依赖领域包和无窗口 Bevy/Rapier。接收 `SimControl` 命令，每个固定步公布 `SimState` 中的球姿态、速度及本步事实 |
| `billiards-game` | 通过 `GamePlugin` 安装仿真，管理 `Session`，汇总 `ShotReport` 并调用规则。工具和桌面玩家均从 `Session::shoot` 出杆 |
| `billiards-desktop` | 用 Bevy 渲染桌面场景，处理鼠标、相机和 HUD。真实击球由会话提交，桌面按照仿真输出更新画面 |

世界使用米、千克和秒。原点在台面中心，X 沿长边，Z 沿短边，Y 向上。球形中的位置描述球心在台面上的投影。`height_m` 表示台呢上表面离地高度，仿真使用台面局部坐标。默认桌内沿为 2.540 × 1.270 m，球半径为 0.028575 m，质量为 0.165 kg。角袋和中袋的 0.084 m、0.087 m 是两袋角之间的净宽。[中国台球协会比赛球台标准，第 4.3 节](https://www.cbsa.org.cn/MobileAdaptations/NewListDetails.aspx?id=66ECC887213BA515&key=8088BC038344C4523B5F8ECBC7425072)

每秒 240 个固定步。每步内部使用 8 个 Rapier 子步和 0.20 mm 的接触预测距离，在最高 5 m/s 出球速度下解析薄切接触。游戏指令和击球报告按外层固定步计时。每步按下列顺序运行。

1. 会话在 `SimSet::Input` 提交复位或已获许可的一杆。复位会丢弃前一杆积存的指令和事实。
2. 仿真施加中心击球并更新球底滑动、滚动阻力。Rapier 完成刚体同步、球球和球库接触求解以及位置回写。球心约束在水平面内，球体保留三轴自转。
3. 仿真检查球心从台内向袋内越过的有限线段，记录接触、入袋和停稳事实，发布球的快照。
4. 会话在 `SimSet::Output` 收集事实，全部在台球停稳后裁决一次。每杆从第一个物理步开始编号。同一步的事实按类型和业务 ID 稳定排序，同一 tick 表示同一离散时间步。

滑动摩擦、滚动阻力、球球和球库恢复系数的起始值依次为 0.20、0.01、0.95、0.85。可以按实测数据校准。台面法线方向的自旋以 10.9 rad/s² 向零衰减，球从滑动转入纯滚动时仍保留这一分量。球杆使用平杆中心击球，当前模型适用于台面内运动。[pooltool 参数](https://pooltool.readthedocs.io/en/stable/autoapi/pooltool/objects/index.html) · [ShootersPool 操作参考](https://www.youtube.com/watch?v=RKlqDBkHF_Q)

## 添加一个球形

在 `assets/practices/` 新建 `three-ball.ron`。以下配置沿用现有器材，在同一张台上放置三球。

```ron
(
    id: "three-ball",
    name: "Three-ball practice",
    table: "chinese-nine-foot",
    cloth: "chinese-cloth",
    aim: (x: 1.0, z: 0.0),
    balls: [
        (id: "cue", role: Cue, position: (x: -0.65, z: 0.0)),
        (id: "one", role: Object, position: (x: 0.15, z: 0.0)),
        (id: "two", role: Object, position: (x: 0.55, z: 0.22)),
    ],
)
```

将 `"practices/three-ball.ron"` 追加到 `assets/catalog.ron` 的 `practices` 列表。重新启动，用 `]` 切到新练习。路径相对于清单，`table` 和 `cloth` 通过 ID 引用已注册的器材。每个球形需要一颗母球和互不重复的球 ID。切换台呢时，复制台呢配置、指定新的 ID 和参数、在 `cloths` 中注册，再更新球形的 `cloth` 引用。

## 接入一种规则

实现 `RuleSet`，在装配应用时传入实例。下面的训练规则要求这一杆至少碰一次库，否则等待玩家复位。若球已入袋也等待复位。

```rust
use billiards_domain::{FactKind, Setup};
use billiards_game::{GamePlugin, RuleSet, Ruling, ShotReport};

#[derive(Clone)]
struct BankPractice;

impl RuleSet for BankPractice {
    fn adjudicate(&mut self, _: &Setup, shot: &ShotReport) -> Ruling {
        let banked = shot.facts.iter().any(|f| matches!(f.kind, FactKind::RailContact { .. }));
        let pocketed = shot.facts.iter().any(|f| matches!(f.kind, FactKind::Pocketed { .. }));
        if banked && !pocketed { Ruling::Continue } else { Ruling::AwaitReset }
    }
}

// 在已有 Bevy App 和 Catalog 的宿主中
// app.add_plugins(GamePlugin::new(catalog).with_rules(BankPractice));
```

有跨杆状态的规则可以实现 `reset(&mut self, setup: &Setup)`，在载入或复位练习时清空状态。物理事实保留球、库边或袋口的业务 ID。无窗口宿主安装 `MinimalPlugins` 和同一 `GamePlugin`，按 `TimeUpdateStrategy::ManualDuration` 推进时间。可运行的接入示例在 `crates/billiards-game/tests/session.rs`。

## 回归验证

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo test -p billiards-sim -p billiards-game --locked
```

最后一条只选取仿真与会话包，适合没有图形设备的环境。回归覆盖滑滚转换、停稳、碰撞速度、袋角与袋口、复位、不同渲染节奏和第三方规则接入。桌面验收依次试打三个球形，使用俯视检查出球方向、碰库与袋口对齐，再复位重复同一杆。

在 Windows 上运行 `python tools/visual_qa/run.py . after` 可复现画质验收，需要 Python 3.10+ 和 Pillow。工具在 `target/visual-qa` 中装配单独的 Release 验收程序，使用游戏本身的输入、相机、渲染和仿真系统。它依次抓取杆后、俯视、中袋、角袋和低侧视图，记录慢移镜头与滚动，并核对五种出杆的碰撞和入袋事实。比较两个版本时，可将第一个参数指向保存的旧工作区，用不同标签分别保存输出。

性能采样使用原生 1920 × 1080 的实际窗口，关闭垂直同步，预热 8 秒，再连续采样 30 秒。脚本在瞄准、运杆和滚动过程中记录相邻帧的实际时间间隔，采样阶段单独运行。用 `perf.json` 查看 P95、P99 和平均帧率，`frame-ms.csv` 保留原始样本。

本次在 RTX 3050 Laptop GPU、Vulkan 驱动 595.97 上连续测得，旧版 P95 为 3.93 ms，新版为 15.52 ms。新版 P99 为 16.18 ms，平均 73.7 FPS，满足此次 P95 ≤ 16.7 ms 的目标。[性能记录](docs/visual-review/windows-1080p.json) · [五组同机位前后对照](docs/visual-review/comparison.webp) · [中袋慢进连续画面](docs/visual-review/slow-pocket.webp)
