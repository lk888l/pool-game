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
| 拉近、拉远杆后视角 | 滚轮 |
| 中心击球 | 按住 `S`，鼠标向后拉，再向前推到触球。前推速度决定出球速度。松开 `S` 可取消未完成的运杆 |
| 切换杆后与正俯视，查看台面内沿和球径 | `O` |
| 载入正碰、切球、碰库 | `1`、`2`、`3` |
| 切换清单中的上一个、下一个练习 | `[`、`]` |
| 复位当前球形 | `R`，球在运动中也能复位 |
| 查看操作、释放或重新捕获鼠标 | 按住 `H` 查看帮助，`Esc` 释放，单击窗口重新捕获 |

两球停稳后可继续从当前位置击球。入袋后其余球仍会完成运动，按 `R` 可重新练习。

## 训练室与球桌美术

桌面程序用 `assets/table-visuals.ron` 按球桌 ID 选取桌体 GLB。模型原点在桌心正下方的地面，单位为米，X 沿长边、Y 向上。清单中的 `reference_m` 顺序为台面内长、台呢离地高度、内宽。新球桌 ID 可先用默认支架试打，待桌体完成后再登记模型。单独传入的练习清单也可以使用随程序分发的美术资源。

球桌以乔氏 Q8 金腿的整桌照片、部件特写和外径为依据。木沿冠部的外部包络为 2.820 × 1.540 × 0.850 m。厂方内沿为 2.540 × 1.260 m，训练台沿用 2.540 × 1.270 m 的内沿和原有球路。桌体包含枫木漆面围板、香槟金插条、六面切角的金腿和弯制铜滑道。库鼻、皮口、袋内衬和棉线网兜按照 `TableSpec::geometry()` 的袋位生成。[乔氏 Q8 金腿配置与细节](https://www.joy147.com/newsinfo/106285.html)

以直径 57.15 mm 的球作尺，默认台面的净长约为 44.4 个球径，净宽约为 22.2 个。默认杆后视点在母球后方约 0.80 m、台呢上方约 0.35 m；滚轮只改变视距。按 `O` 可从正上方按比例看球路：正交投影不会让远库变窄，木沿外框按窗口宽高比自动取景，为上方的信息卡和下方的提示留出空间。[同一球形的 1080p 取景对照：左为调整前，右为调整后](docs/visual-review/table-framing.webp)。

库边宽度按俯视投影、从直库鼻线向外计算。当前模型的包布段为 60 mm，其外长边有 75 mm 木沿、端边有 80 mm 木沿。这是参照实机 ShootersPool 的乔氏桌和厂方照片做的美术取值，不是厂方公布的截面数据。包布从库鼻向木沿缓升，接缝在袋口处绕过木沿的圆角，碰撞鼻线与袋口捕获线不随美术截面移动。

乔氏配置表列出的台呢为利百文 8848。台面采用 2048² 的颜色、法线和粗糙度贴图，每块纹理覆盖 96 mm，附完整 mip 链和 8 倍各向异性过滤。短绒的纤维方向沿台面长轴，各条库布沿自身长轴包覆库鼻。着色器对矩形灯面采样，按入射方向、观察方向和倒伏绒毛的角度计算掠射光泽。材质参数按厂方照片调校。[利百文中式 8848](https://www.liberwintex.com/Chinese/76.html) · [Filament 布料反射模型](https://google.github.io/filament/main/filament.html#materialsystem/clothmodel)

桌面程序默认最大化，以原生窗口像素前向渲染，使用 2× MSAA；画质验收程序另行关闭垂直同步。母球、号码球和纯色球共用一层不透明抛光树脂，法线采用线性 RGBA16F，粗糙度包含稀疏的球面微磨痕；红点和号码只改变底色，不产生浮雕或独立清漆高光。双条灯罩、金属包边和暗色灯壳按实际尺寸反射，灯条边缘按像素覆盖过滤；辅助投影灯不会在球上留下第三个圆点。球面反射有限大小的桌面，靠近球底的台呢接触阴影和库鼻下方的阴影也参与计算。受光的台呢还为球体下半部提供漫反射回光。桌下的静态遮蔽由桌体网格烘焙，随桌体一起缩放。

可在 Blender 中打开 `art/q8-cabinet.blend` 和 `art/training-luminaire.blend`。在仓库根目录依次执行下列命令，第一步用 NumPy 和 Pillow 生成桌体 GLB，第二步用 Blender 4.5 LTS 同步可编辑模型、烘焙桌下遮蔽并导出灯具。使用安装了 NumPy、SciPy 和 zstandard 的 Python 运行最后一条命令，可单独重烘台呢、木沿和皮口。

```sh
python art/build_q8_glb.py
blender --background --factory-startup --python art/build_models.py
python art/materials/bake.py cloth timber leather
```

单独重烘球体底色和抛光贴图时运行 `python art/materials/bake.py balls`，重烘球体专用环境探针时运行 `python art/bake_ball_probe.py`。球体的 ORM 绿色通道存储绝对感知粗糙度，材质倍率保持为 1.0；不要与旧版粗糙度倍率贴图混用。

训练室的共享反射贴图位于 `assets/studio`，可用 `python art/bake_studio_probe.py` 重烘，供桌体、金属等表面使用。球体改用同目录的 `ball-room-specular.ktx2` 和 `ball-room-diffuse.ktx2`，两者来自同一原创房间辐亮度场；镜面查询按房间包围盒校正视差。球体探针不烘入顶灯和绿色台呢光带，避免与动态灯具反射及台呢回光重复叠加。清单中的 `feet_xz_m` 对应调平脚在模型空间的接地点。桌面层还在入袋事实发生后播放约 0.21 秒的落袋动作，击球报告使用实际越过捕获线的物理步。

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

在 Windows 上运行 `python tools/visual_qa/run.py . after` 可复现画质验收，需要 Python 3.10+ 和 Pillow。工具在 `target/visual-qa` 中装配单独的 Release 验收程序，使用游戏本身的输入、相机、渲染和仿真系统。它依次抓取杆后、俯视、中袋、角袋、低侧、顺逆绒向，以及号码球和母球的同光照近景，记录慢移镜头与滚动，并核对五种出杆的碰撞和入袋事实。比较两个版本时，可将第一个参数指向保存的旧工作区，用不同标签分别保存输出。

性能采样使用原生 1920 × 1080 的实际窗口，关闭垂直同步，预热 8 秒，再连续采样 30 秒。脚本在瞄准、运杆和滚动过程中记录相邻帧的实际时间间隔，采样阶段单独运行。用 `perf.json` 查看 P95、P99 和平均帧率，`frame-ms.csv` 保留原始样本。

[最新树脂球对照（左为本轮修改前，右为修改后）](docs/visual-review/resin-phenolic.webp) · [材质实现、素材来源和验证记录](docs/visual-review/resin-phenolic.md)。两列使用相同的球形、机位、灯光和曝光；只使用本工程的渲染画面。[前一轮母球与 1 号球对照](docs/visual-review/resin-finish.webp)。[上一轮的库边与球体对照](docs/visual-review/q8-rail-resin.webp)

上一轮 Q8 调整在 RTX 3050 Laptop GPU、Vulkan 驱动 595.97 上测得的平均帧率分别为 48.6 和 27.3 FPS，P95 帧时间分别为 22.32 和 42.04 ms。两次运行的整卡利用率中位数均为 99%。[整桌与袋口同机位对照](docs/visual-review/q8-8848.webp) · [台呢顺逆绒向对照](docs/visual-review/q8-8848-nap.webp) · [1080p 采样记录](docs/visual-review/q8-8848-1080p.json)

更早的训练室优化记录保存在这里。[当时的性能数据](docs/visual-review/windows-1080p.json) · [五组同机位对照](docs/visual-review/comparison.webp) · [中袋慢进连续画面](docs/visual-review/slow-pocket.webp)
