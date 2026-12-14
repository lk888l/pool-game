# 中式台球仿真框架

这个 Rust 工作区提供可独立运行的台球仿真、练习会话和 Windows 3D 桌面游戏。启动后直接进入自由模式，母球和 15 颗号码球已经摆好，可以开球，也可以自行摆球。游戏与无窗口回归测试共用球桌、击球命令、Rapier 求解器和规则接口。

[写实球房与 1080p 实测](docs/visual-review/studio.md) · [同机位对照](docs/visual-review/studio-pairs.webp) · [按住 E 调打点、松开后用 S 开球](docs/visual-review/studio-tip.webp) · [整架开球动图](docs/visual-review/studio-break.webp)

## 启动与操作

使用 Rust 1.97.1 或更高版本及 Windows MSVC 工具链。在仓库根目录执行以下命令。首次构建会编译 Bevy 渲染器。

```sh
cargo run --release
```

也可以向程序传入内容清单的路径，例如 `cargo run --release -- assets/catalog.ron`。省略参数时，程序依次在当前目录、可执行文件所在目录和源码开发目录查找 `assets/catalog.ron`。分发时将 `target/release/billiards-desktop.exe` 和 `assets` 放在一起，复制资源时排除个人设置 `*.player.ron`。按 `F11` 可以在窗口和当前显示器的原生全屏之间切换。

| 操作 | 输入 |
| --- | --- |
| 瞄准，调整视角高度 | 左右、前后移动鼠标 |
| 缩放击球视角 | 按住左键，鼠标前推放大、后拉缩小，在 0.5–2 倍之间连续调节。松手保留倍率，瞄准方向不变 |
| 精细瞄准 | 按住任意一侧 `Shift` 或鼠标右键，锁定俯仰，只调整水平方向 |
| 调整母球打点 | 杆后瞄准时按住 `E` 移动鼠标。上推打高杆，下拉打低杆，左右移动加塞。松开 `E` 确认，调整期间镜头保持不动 |
| 微调、回中与取消 | 按住 `E` 时，`Shift` 可双轴微调，右键回中，`Esc` 撤销本次调整 |
| 切换中式小头、斯诺克小头、美式大头 | `C`，或在设置中点选 |
| 打感设置 | 球停稳时按 `F2`，拖动滑块，方向键选行及微调，`Tab` 切页，`Home` 恢复默认，`F2` 或回车保存，`Esc` 取消 |
| 按选定打点试杆 | `T` 出球 2.0 m/s，`Shift + T` 出球 4.5 m/s，受当前台呢的最高速度限制 |
| 拉近、拉远杆后视角 | 滚轮 |
| 运杆击球 | 按住 `S`，鼠标后拉再前推到触球。前推越快，出球越快。同样杆速下，打点越偏，初速越低。提前松开 `S` 取消运杆并保留打点 |
| 跳过余转 | 所有在台球都停止平移且仅剩原地侧旋时，按空格结束余转。球仍在滚动或低杆即将回拉时无效 |
| 保持当前视角移动母球 | 按 `M` 后移动鼠标，按住 `Shift` 可微调。单击左键或再按 `M` 放下 |
| 浏览全台、摆球 | 按 `O` 进入俯视，左键拖动桌上任意球或左上角的落袋球，松开放下。也可先点球，再点击空位。再按 `O` 返回杆后 |
| 取消摆球 | 右键或 `Esc`。切换视角、打开设置或切出窗口也会取消尚未放下的球 |
| 一键打乱号码球 | 全台停稳后按 `F3`，将所有号码球（包括已落袋的球）随机摆回台面。母球、瞄准方向和倍率保持不变。杆后和俯视下均可反复使用 |
| 回放上一杆 | `R` 进入回放，再按 `R` 或 `Esc` 返回当前球局。球还在运动时按 `R` 会预约停稳后播放，再按一次可取消 |
| 切换无边框全屏与窗口 | `F11`，沿用当前显示器的原生分辨率和刷新率 |
| 查看操作、释放或重新捕获鼠标 | 按住 `H` 查看帮助，`Esc` 释放，单击窗口重新捕获 |

每次全台停稳后都能继续击球或摆球，杆数不限。母球落袋后会在停球时自动回到台心，台心被占用时会向周围寻找空位。号码球落袋后留在球栏，随时可以在下一杆前取回。全台摆球时，松手的位置若越界、压库或与其他球重叠，球会留在原处。

## 上一杆回放

游戏实拍 · [角袋 10 号球慢放与桌外滑道](docs/visual-review/replay-corner.webp) · [中袋母球慢放与桌外滑道](docs/visual-review/replay-side.webp)

按 `R` 进入自由镜头。想看进袋时，按 `F` 跳到进袋前，以四分之一速度观察袋角和下落。按 `V` 从袋网外侧重看同一次进袋，能看到球经过束口、弹上双轨、滚动和停下。每个机位都可以继续移动，时间轴上的金色短线标出各次进袋。

| 回放操作 | 按键 |
| --- | --- |
| 自由移动 | 鼠标转向，`W A S D` 前后左右，`Q` 下降，`E` 上升，滚轮沿视线移动 |
| 调整镜头速度 | 按住 `Shift` 快移，按住 `Ctrl` 微调移动、转向和滚轮 |
| 切换取景 | `F` 逐个查看落袋，`V` 切换当前袋的内外视角，`O` 回到全台远景 |
| 控制播放 | `空格` 暂停或继续，播完后按空格重播。`Home` 从头播放 |
| 调整进度 | `←` / `→` 后退或前进 0.5 秒。暂停时每次移动 1/60 秒 |
| 慢放或快放 | `↓` / `↑` 减半或加倍，范围为 0.125× 到 2× |
| 查看帮助和退出 | 按住 `H` 查看帮助，按 `R` 或 `Esc` 返回。切出窗口时自动暂停，回来后单击窗口，再按空格继续 |

回放只在内存中保留最近一杆。按 `S` 出杆时记录击球前最多 1.5 秒的运杆，按 `T` 试杆时用短引杆表示出杆力度。回放不再执行击球或裁决，退出时保留当前球位、瞄准和倍率。母球即使已经回到台心，回放里也能看到完整落袋过程。重新摆球、换杆或保存设置不会改写已经录好的球路。

## 练习打点与让点

按住 `E` 后，右上角的白球放大，红点和 3D 皮头同步移动。十字中心代表中杆，内圈代表偏心极限，默认球组可偏离中心约 14.29 mm。打点从杆后观察，上方为高杆，右方为右塞。鼠标从中心移动约 160 个计数即可到达内圈。斜向移动可以打高右塞、低左塞等组合杆法。调整期间切换视角、摆球、打开设置或切出窗口会撤销尚未确认的调整。成功出杆后下一杆自动回中。

1. 练习**高低杆**时，把两球的球心间距摆到约 18 cm，瞄准正碰。分别用高杆、中心和低杆按 `T`，比较碰撞后的跟进和回拉。再把两球拉远，观察后旋怎样被台呢逐渐消耗。
2. 练习**让点**时，可在同一球位、同一打点下分别用 `T` 和 `Shift + T` 出杆。右塞让母球先往左偏，再逐渐向右回弯，左塞则相反。两杆的初始偏角相同，轻杆更早回弯。游戏保留杆轴方向，由玩家根据距离和力度自行补偿。
3. 观察**齿轮效应**时，先补偿母球初偏，保持碰撞厚度一致。右塞正碰会使目标球带上反向侧旋并向左偏。切球时，适量外塞能抵消横向的接触滑动，继续增加外塞会反转抛掷方向。

## 试打与调校

按 `Shift + T` 大力开球，按 `O` 观察球路。停稳后可以把一颗号码球放在中袋前，再把母球移到合适位置。按 `O` 返回杆后瞄准，按住 `S` 后拉前推练习进球。俯视下也能沿当前瞄准方向按 `T` 试杆。

停稳后，杆后视角右上角和 `F2` 面板下方会显示上一杆的母球路程，以及母球第一次碰库前后的球速。路程按每个物理步的球心位移累加，不含入袋后的下落和重新摆球的位移。碰库读数包含沿库速度，斜入库时不能直接用出入速比推算回弹系数。想对比两组参数，保存后用 `O` 调整到相同球位，保持瞄准方向和试杆力度一致。

碰库验收用例的出杆方向为 (0.8, 0.6)，出球速度为 2.0 m/s。下表记录写实版在本机的验收结果，两次只改动「库边回弹」。

| 库边回弹 | 第一次入库 | 第一次离库 | 碰库次数 | 母球路程 |
| ---: | ---: | ---: | ---: | ---: |
| 0.810（默认） | 1.382 m/s | 1.020 m/s | 3 | 3.865 m |
| 0.790 | 1.382 m/s | 1.012 m/s | 3 | 3.784 m |

- **碰库太远**时先把「库边回弹」从 0.810 降到 0.790。轻杆合适、重杆太远时，只把「重碰库降幅」从 0.220 提到 0.240。两项的差是重碰库时的最低回弹比。
- **擦库角度**主要受「库布摩擦」影响。默认值为 0.300。斜入库时，摩擦会同时改变沿库速度、滚动和侧旋。设为 0 会关闭碰库瞬间的旋转传递。只想缩短纯滚动距离时，调高「滚动阻力」即可。
- **侧旋衰减**可在 0.1–30.0 rad/s² 之间调整，方向键每次微调 0.1 rad/s²。数值越小，侧旋保持越久。出现「原地旋转」提示时可等球自然停转，也可按空格跳过余转。
- **出杆偏移倍率**位于 `F2` 的「鼠标与出杆」页。三支杆共用，默认 1.00，范围 0–2.00，步长 0.05。设为 0 只关闭出杆瞬间的侧向偏角，保留旋转、回弯和球间摩擦。旧版个人设置自动采用默认倍率。
- **碰库前后旋衰减**在 `F2` 的「台面与球速」页调整。默认倍率为 1.00，可在 0.10–2.00 之间以 0.05 为步长微调。想让前旋、后旋保持更久，可以先试 0.50。倍率同时影响碰库时的前后旋损失和离库后的滑动摩擦。调低时滑动会持续更久，球的走位也会改变。球恢复纯滚动或碰到其他球后，台呢摩擦恢复正常。即使库布摩擦为 0，离库后的滑动阶段仍受倍率影响。
- **切球偏移**用「球间摩擦倍率」调。0 关闭球间摩擦，1 使用原始拟合。球球回弹控制正碰时向目标球传递的速度。
- **瞄准**默认横向 0.85、纵向 0.70 毫弧度/鼠标计数，精瞄倍率 0.16。按住精瞄时，每个计数在一米处对应约 0.14 mm 横移。平滑时间默认 12 ms，可设为 0。按下 `S` 即锁定屏幕上的方向，前推时用约 18 ms 的速度平滑减小单帧波动，单独用「运杆倍率」调出杆速度。

保存后可直接继续下一杆，既有球位和上一杆记录保留。默认清单的个人设置保存在 `assets/catalog.player.ron`，其他清单使用同目录的 `<清单名>.player.ron`。换杆快捷键会记住选择。球台设置按台呢 ID 共用，修改后保存该台呢的整份参数。要重新使用 [台呢文件](assets/cloths/chinese-cloth.ron) 的默认值，按 `F2`、`Home`，再保存。这也会重置鼠标和球杆。目录不可写或已有设置文件无效时，界面会提示仅在本次运行生效。

## 训练室与球桌美术

桌面程序用 `assets/table-visuals.ron` 按球桌 ID 选取桌体 GLB。模型原点在桌心正下方的地面，单位为米，X 沿长边、Y 向上。清单中的 `reference_m` 顺序为台面内长、台呢离地高度、内宽。新球桌 ID 可先用默认支架试打，待桌体完成后再登记模型。单独传入的练习清单也可以使用随程序分发的美术资源。

球桌以乔氏 Q8 金腿的整桌照片、部件特写和外径为依据。木沿冠部的外部包络为 2.820 × 1.540 × 0.850 m。厂方内沿为 2.540 × 1.260 m，训练台沿用 2.540 × 1.270 m 的内沿和原有球路。桌体包含枫木漆面围板、香槟金插条、六面切角的金腿和弯制铜滑道。库鼻、皮口、袋内衬和棉线网兜按照 `TableSpec::geometry()` 的袋位生成。[乔氏 Q8 金腿配置与细节](https://www.joy147.com/newsinfo/106285.html)

以直径 57.15 mm 的球作尺，默认台面的净长约为 44.4 个球径，净宽约为 22.2 个。默认杆后视点在母球后方约 1.08 m、台呢上方约 0.25 m，仰角 11.7°。从 1 倍缩到 0.5 倍时，相机沿着母球与视点的连线后移，垂直视场角保持 25°，避免画面边缘出现广角拉伸。从 1 倍放大到 2 倍时，相机在原位收窄视场，方便瞄准远球。滚轮只改变视距。

按 `O` 可切换到正俯视。正交投影保持两端库边等宽，木沿外框按窗口宽高比自动取景，为上方的信息卡和下方的提示留出空间。[上一版的 1080p 取景对照（左为调整前，右为调整后）](docs/visual-review/table-framing.webp)。

库边宽度按俯视投影从直库鼻线向外计算。包呢段宽 60 mm，长边木沿宽 75 mm，端边木沿宽 80 mm。包呢顶面保持水平，与木沿齐平，接缝沿木沿圆角延伸到袋口。

按贴库球的侧视比例，库顶高出台面 38 mm，约为球径的三分之二。直径 57.15 mm 的球贴库时，球顶高出库顶 19.15 mm。台面离地 812 mm，木沿顶面离地 850 mm。

库鼻在球心高度与球相切，上下两侧随即向木沿收进。直库截面上，距碰撞鼻线 0.3 mm 以内的包呢高度约为 4.7 mm。上方的小圆角接入水平顶面，下方的斜面收进约 17 mm 后贴合台面。靠近袋口时，斜面逐渐收窄，与石板切口衔接。这些尺寸是参考 ShootersPool 的乔氏桌画面和厂方照片所做的美术取值。碰撞鼻线与袋口捕获线仍由球桌规格决定。

乔氏配置表列出的台呢为利百文 8848。台面采用 2048² 的颜色、法线和粗糙度贴图，每块纹理覆盖 96 mm，附完整 mip 链和 16 倍各向异性过滤。短绒的纤维方向沿台面长轴，各条库布沿自身长轴包覆库鼻。着色器沿七块灯面计算直射光，用 Charlie 分布和 Neubelt 可见性表现短绒的掠射光泽。开球线和三个球点参与同一套光照，球影从线上经过时白线也会变暗。[利百文中式 8848](https://www.liberwintex.com/Chinese/76.html) · [Filament 布料反射模型](https://google.github.io/filament/main/filament.html#materialsystem/clothmodel)

桌面程序默认最大化，以原生窗口像素前向渲染，采用单一写实档、深度预通道、4× MSAA 和轻量 HDR 辉光。球组参考 [Aramith Tournament Pro-Cup TV](https://aramith.com/regular-range-pool/) 和 [TV 配色说明](https://www.pooldawg.com/pool-table-accessories/pool-and-billiard-balls/billiards-snooker-and-pool-ball-sets/aramith-tournament-pro-cup-tv-set)。母球六红点，4/12 粉色，7/15 棕色，9–15 为条纹球。自制数字图集、双色嵌圈和条纹随物理姿态旋转。球面使用同一层抛光树脂，法线采用线性 RGBA16F，粗糙度包含稀疏微磨痕。顶灯由两条长灯和五条横灯组成。球面按反射方向比较台面、库边、袋口、球杆和全桌可见球的距离。邻球反射包含旋转后的号码、条纹和母球红点。台面按 32 × 16 个区域筛选附近的球，再计算灯面被球和球杆遮住的比例。

球杆按 [10.5 mm 中式碳纤维杆](https://www.woodscues.com/products/3-4-joint-carbon-fiber-shaft-chinese-8-ball-cue)、[白蜡木斯诺克杆](https://peradon.com/media/136600/40256-peradon%202019%20lo-res.pdf) 的结构制作。斯诺克杆采用 9.5 mm 皮头、黄铜先角、白蜡木前节和乌木插花。前节以略带倾角的年轮与锥面相交生成[朝向皮头的剑纹](https://www.snookercoaching.co.uk/tech3_.pdf)。保留的美式杆使用 12.5 mm 皮头。三款皮头按各自的球冠弧度对准选定接触点，换杆保留打点、瞄准方向和物理参数。杆身的纵向纤维、皮头的巧粉及金属拉丝都有独立的微表面贴图。球杆倒影直接读取生成杆身网格的每一段长度与半径。

可在 Blender 中打开 `art/q8-cabinet.blend`。在仓库根目录运行下列命令，第一步用 NumPy 和 Pillow 生成桌体 GLB，第二步用 Blender 4.5 LTS 同步可编辑模型。当前七条灯的尺寸与辐亮度记录在 `assets/studio/canopy.ron`，运行时灯具、材质和离线烘焙共用这份数据。使用安装了 NumPy、SciPy 和 zstandard 的 Python 运行最后一条命令，可单独重烘台呢、木沿、皮口和杆身细节。

```sh
python art/build_q8_glb.py
blender --background --factory-startup --python-exit-code 1 --python art/build_models.py -- --cabinet-only
python art/materials/bake.py cloth timber leather cue
```

重烘六红点底色、旧版 1 号球和共享抛光贴图时运行 `python art/materials/bake.py balls`。球体 ORM 绿色通道存储绝对感知粗糙度，材质倍率应保持为 1.0。旧的 `art/bake_ball_probe.py` 和 `ball-room-*.ktx2` 仅供历史版本回归测试使用。

球房由 Blender Cycles 离线烘焙。`gallery.glb` 的第一套 UV 控制表面纹理，第二套 UV 对应 2048² 的间接光和静态直射光贴图。球体、木漆和金属共用 `assets/studio/training-room-*.ktx2`。球体额外按房间包围盒校正视差。环境捕获时移除桌体和可见灯面，避免顶灯或台呢倒影出现两次。修改球房几何或灯具时，在仓库根目录执行以下命令并重新编译程序。已有资源可直接运行游戏，无需安装 Blender。

```sh
python -B art/pack_gallery.py --surfaces
blender --background --factory-startup --python-exit-code 1 --python art/bake_gallery.py
python -B art/pack_gallery.py
python -B -m unittest discover -s art -p test_gallery.py
```

清单中的 `feet_xz_m` 对应调平脚在模型空间的接地点。球房光照贴图包含桌体和桌腿的遮挡，默认桌体不再叠加旧版双灯的 `floor_shadow`。若只改了桌体，已有完整烘焙的中间文件时，可给 Blender 命令末尾追加 `-- --light-only` 并执行 `python -B art/pack_gallery.py --light-only`，保留空房间的反射贴图。旧版双灯的模型和地面遮罩可分别通过省略 `--cabinet-only` 和指定 `--legacy-floor` 重新生成。

### 袋角、袋网与回球滑道

默认角袋用半径约 75.7 mm 的圆弧转过 45°，沿对角线延伸约 50.9 mm，两侧接近平行，每侧仅外张 1°。中袋用横向半径约 51.4 mm、纵向半径约 70.0 mm 的椭圆弧转过 90°，越过石板边缘后仍逐渐收窄。角袋和中袋最窄处分别保留 84 mm 和 87 mm。这些尺寸和角度根据参考图的俯视与贴台轮廓估算。可见库鼻与 Rapier 碰撞线取自同一组点。

袋口有包布的石板弧边、翻卷皮口、缝线和金属束口。外侧的浅色皮裙带有分段压线、沿曲面压印的字样和波浪形下摆。近看时棉绳在交点处交替编织，球经过时袋网随球的位置局部张开。拉远后保留网孔轮廓，减少单股细节。袋网形变由当前球位决定，回退和暂停时也能一致重现。球面倒影按袋口轮廓、台面与木沿的外缘计算遮挡，球从袋内进入滑道时，顶灯反光也会随之变化。

斜入袋时，球心刚越过石板仍可能碰到另一侧袋角。程序会检查球下落最初 2 mm 内是否会碰到库鼻，若会，先由 Rapier 处理碰撞。慢球刚探出袋沿时还会根据转速和滑动方向判断低杆能否把球拉回台面。

球过袋口后保留入袋时的速度与三轴旋转。袋内每个固定步再分成 4 个子步，计算重力、石板边缘支撑、皮口反弹、袋网摩擦、落轨跳动、弯道滚动和末端回弹。袋网和轨道采用几何约束近似，渲染与仿真共用袋形和轨道曲线。每条滑道最多展示六颗球，再有球进入时最早一颗转入球栏，仍可在俯视模式下取回。

## 模块与固定步

| 包 | 使用方与边界 |
| --- | --- |
| `billiards-domain` | 普通 Rust 数据和内容加载器。它校验配置，并从台面规格生成可见库边、碰撞轮廓和袋口判定线 |
| `billiards-sim` | 依赖领域包和无窗口 Bevy/Rapier。接收 `SimControl` 命令，每个固定步公布 `SimState` 中的球姿态、速度及本步事实 |
| `billiards-game` | 通过 `GamePlugin` 安装仿真，管理 `Session`，汇总 `ShotReport` 并调用规则。工具和桌面玩家均从 `Session::shoot` 出杆 |
| `billiards-desktop` | 用 Bevy 渲染桌面场景，处理鼠标、相机和 HUD。真实击球由会话提交，桌面按照仿真输出更新画面 |

世界使用米、千克和秒。原点在台面中心，X 沿长边，Z 沿短边，Y 向上。球形中的位置描述球心在台面上的投影。`height_m` 表示台呢上表面离地高度，仿真使用台面局部坐标。默认桌内沿为 2.540 × 1.270 m，球半径为 0.028575 m，质量为 0.165 kg。角袋和中袋的 0.084 m、0.087 m 是两袋角之间的净宽。[中国台球协会比赛球台标准，第 4.3 节](https://www.cbsa.org.cn/MobileAdaptations/NewListDetails.aspx?id=66ECC887213BA515&key=8088BC038344C4523B5F8ECBC7425072)

每秒 240 个固定步。每步内部使用 8 个 Rapier 子步和 0.20 mm 的接触预测距离，在最高 5 m/s 出球速度下解析薄切接触。游戏指令和击球报告按外层固定步计时。画面在相邻两个固定步之间插值，球号、贴地阴影和邻球反射跟随同一姿态。击球后按杆速播放短暂的送杆与收杆动作，送杆幅度受前方球位限制。每步按下列顺序运行。

1. 会话在 `SimSet::Input` 提交复位或已获许可的一杆。复位会丢弃前一杆积存的指令和事实。
2. 仿真按杆向、打点和初速施加击球冲量，更新球底滑动和滚动阻力。Rapier 完成刚体同步、接触求解和位置回写。在台面上时球心约束在水平面内，球体保留三轴自转。
3. 仿真检查球心是否越过袋口，慢球另检查弧形石板边缘的支撑。记录接触、入袋和停稳事实，同时推进袋内与滑道上的球。
4. 桌面回放在 `SimSet::Snapshot` 按 240 Hz 记录每颗球的位置和姿态，压缩静止区段。此时落袋的母球仍在滑道上。
5. 会话在 `SimSet::Output` 收集事实，台面与滑道全部停稳后裁决一次。每杆从第一个物理步开始编号。同一步的事实按类型和业务 ID 稳定排序，同一 tick 表示同一离散时间步。

### 击球指令与旋转

无窗口宿主可以使用 `ShotCommand::centered(direction, speed_mps)` 构造中心击球。原来直接使用结构体字面量的调用方需要补充 `tip` 和 `squirt_scale`。以下示例沿 +X 瞄准，以 2 m/s 出球，打高右塞。

```rust
use billiards_domain::{CueTipOffset, Point, ShotCommand};

let shot = ShotCommand {
    tip: CueTipOffset { side: 0.3, height: 0.2 },
    ..ShotCommand::centered(Point::new(1., 0.), 2.)
};
assert!(session.shoot(shot));
```

`direction` 是初偏发生前的水平杆向，`speed_mps` 是母球实际初速。打点用球半径作单位，横纵坐标满足 `side² + height² ≤ 0.25`。桌面 `S` 运杆用 `CueTipOffset::speed_factor` 把中心杆速换算成偏心初速，等效杆重 0.567 kg，默认满塞约为中心初速的 67.4%。试杆和无窗口指令直接使用给定初速。每杆的参数保存在 `ShotReport::command` 中。

击球模型参考 pooltool 的[瞬时接触](https://github.com/ekiefl/pooltool/blob/main/pooltool/physics/resolve/stick_ball/instantaneous_point/__init__.py)与[偏移角](https://github.com/ekiefl/pooltool/blob/main/pooltool/physics/resolve/stick_ball/squirt.py)。按实心球惯量计算自转，默认球与杆头等效质量之比取 30，打满左右塞时初偏约 1.89°。杆尾固定抬高约 3.72°，产生绕前进方向的少量旋转，台呢在滑动期带来回弯，恢复纯滚动后球路变直。参见 [Dr. Dave 对偏移、回弯与抛掷的说明](https://drdavepoolinfo.com/faq/sidespin/aim/effects/)。这些参数用于平面仿真，未实现跳球或自由抬杆。

在默认台呢上打满右塞，打点高度为 0，偏移倍率为 1.00。下表记录了母球沿瞄准方向前进 50 cm 时的净偏移。满左塞的数值相同、方向相反。实际进球还要考虑厚度和目标球抛掷。

| 出球速度 | 母球向左偏移 |
| ---: | ---: |
| 1.0 m/s | 约 2.5 mm |
| 2.0 m/s（`T`） | 约 9.6 mm |
| 4.5 m/s（`Shift + T`） | 约 15.7 mm |

两球球心相距 18 cm 时，沿球心连线以 2.0 m/s 击球。碰后 0.20 秒内，打点在 −0.4R 的低杆回拉约 3.1 cm，中杆跟进约 1.6 cm，+0.4R 的高杆跟进约 5.0 cm。将球心间距拉到 1.4 m，同一记低杆的后旋在途中耗尽，碰后转为跟进约 3.3 cm。

### 碰撞和速度

默认参数根据中式训练台的手感调校，未对真实乔氏胶条或 ShootersPool 内部参数做测量。[中台协比赛球台标准](https://www.cbsa.org.cn/MobileAdaptations/NewListDetails.aspx?id=66ECC887213BA515&key=8088BC038344C4523B5F8ECBC7425072) 用从发球线大力击向底库后的四库半（±200 mm）检验整桌，没有给定具体出杆速度或单次碰库系数。[Mathavan 等的斯诺克直库实验](https://drdavepoolinfo.com/physics_articles/Mathavan_IMechE_2010.pdf) 报告的纯滚垂直入库平均出入速比约为 0.818，同时说明了接触高度与旋转的重要性。台面上的运动使用平面近似，库鼻与袋角采用可见轮廓。

| 设置 | 轻碰 | 重碰 | 切向响应 |
| --- | ---: | ---: | --- |
| 球库法向恢复系数 | 0.810 | 0.590 | 库布摩擦 0.300 |
| 球球法向恢复系数 | 0.960 | 0.925 | Alciatore 拟合 × 0.92 |

- 使用接触点法线上的相对接近速度，低于 0.8 m/s 取轻碰值，高于 4.5 m/s 取重碰值。区间内将速度归一化为 `t`，降幅乘以 `t²(3−2t)`。大力擦库时，沿库分量不会触发额外法向损耗。
- 新球球接触在一个物理子步内回推相切时刻。球间摩擦取两球接触点的相对切向速度，含双方自转，参考 [Alciatore 拟合与碰撞研究](https://link.springer.com/article/10.1007/s11071-021-07117-4)。将 `ball_friction` 改为 `Frictionless` 或省略可关闭球间摩擦。
- 对固定步内只相碰一次且没有其他接触的两球，使用相切时的法线和径向力臂重新解算这一对球的冲量，按接触前后时间分别更新球位与姿态。切向冲量取库仑上限与消除滑动所需冲量中的较小值，参考 pooltool 的[球间碰撞](https://github.com/ekiefl/pooltool/blob/main/pooltool/physics/resolve/ball_ball/frictional_inelastic/__init__.py)及[外塞抵消实验](https://github.com/ekiefl/pooltool/blob/main/sandbox/ball_ball_collisions.py)。同一步发生多球或球库联合碰撞时保留 Rapier 联合求解结果。
- 滑动摩擦 0.20，滚动阻力 0.009，侧旋以 7.5 rad/s² 衰减。旧清单省略速度区间、球球降幅、摩擦倍率或侧旋衰减时，分别取 (2, 5) m/s、0、1、10.9 rad/s²。旧清单省略库边降幅和库布摩擦时两者均为零。
- 正碰等质量静止球时，目标球获得入射法向速度的 `(1 + e) / 2`，轻杆约 98%，重杆约 96.25%。入库时则按 `e` 反弹。离库时球底通常还在滑动，台呢摩擦继续改变球速和滚动方向，直至恢复纯滚动。
- 库鼻的有效接触点高于球心 0.15 个半径，约为球径的 0.575 倍高。这个数值根据两库球的红点运动调校。碰撞检测仍沿用可见的库边和袋肩轮廓。求解器让法线通过球心，沿库摩擦则同时改变侧旋和沿库滚动。「碰库前后旋衰减」只缩放垂直撞向库边的滚动损失，以及随后重新滚动前的滑动摩擦。

运行 `cargo test -p billiards-sim --test dynamics -- --nocapture` 可查看正碰库、擦库、正逆侧旋对照和薄切误差。下表用母球在距长库接触线 0.60 m 处垂直出杆，速度单位均为 m/s。入库读数取碰撞前一固定步，离库读数取发生碰撞的固定步末。

| 出杆 | 入库 | 刚离库 | 再过 0.20 s |
| ---: | ---: | ---: | ---: |
| 1.00 | 0.653 | 0.529 | 0.365 |
| 2.00 | 1.422 | 1.128 | 0.799 |
| 4.50 | 4.230 | 2.506 | 2.114 |

### 斜碰与侧旋对照

两段 60 帧录像中的球心轨迹和红点位置用于估算碰库前后的旋转。下表取每次碰库后约 0.10 秒的角速度大小，单位为 rad/s。受透视和重复帧影响，录像读数只用于校准量级和方向。

| 球路 | 录像估算 | 默认参数仿真 |
| --- | ---: | ---: |
| 以 0.80 m/s 近正碰，反向滚动 | 约 16 | 16.1 |
| 向短库 0.67 m/s、沿库 0.76 m/s，第一库后侧旋 | 约 19 | 19.6 |
| 约 0.36 秒后碰长库，第二库后同向侧旋 | 约 15 | 14.9 |

另用固定库边回弹 0.80、库布摩擦 0.14 检查顺逆塞。来球以 1 m/s 纯滚动，沿库 0.6 m/s、向库 0.8 m/s。各格为刚离库时的速度（m/s）和相对法线的角度。[Mathavan 对照模型](https://github.com/ekiefl/pooltool/blob/b0d23067c9eb6002397da577217f83af9a1b9bc3/pooltool/physics/resolve/ball_cushion/mathavan_2010/model.py) 采用 0.635 球径库鼻。

| 入库侧旋 | 游戏求解 | Mathavan 对照 |
| --- | --- | --- |
| 无 | 0.808 / 37.59° | 0.781 / 35.54° |
| 顺塞 +40 rad/s | 0.930 / 46.51° | 0.934 / 46.99° |
| 逆塞 −40 rad/s | 0.769 / 33.72° | 0.753 / 32.43° |

上表直接指定入库侧旋。另用实际击球指令从 (0.30, −0.40) 沿 (0.6, −0.8) 以 2.0 m/s 试杆，默认台呢下逆塞、中杆、顺塞的离库角度分别约为 17.5°、33.3° 和 47.0°，打点横向偏移分别为 −0.35R、0、+0.35R。

## 自定义开局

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

复制 `assets/catalog.ron` 为 `assets/three.ron`，将副本的 `practices` 改为 `["practices/three-ball.ron"]`，运行 `cargo run --release -- assets/three.ron`。桌面版使用清单的首个球形作为自由模式的开局。路径相对于清单，`table` 和 `cloth` 通过 ID 引用已注册的器材。每个球形需要一颗母球和互不重复的球 ID。目标球 ID 使用 `"1"` 到 `"15"` 可指定对应号码，其他 ID 按目标球在列表中的顺序循环分配。切换台呢时，复制台呢配置、指定新的 ID 和参数、在 `cloths` 中注册，再更新球形的 `cloth` 引用。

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

最后一条只选取仿真与会话包，适合没有图形设备的环境。回归覆盖滑滚转换、停稳、碰撞速度、袋角与袋口、复位、不同渲染节奏、摆球与连续击球和第三方规则接入。

在 Windows 上运行 `python tools/visual_qa/run.py . pockets --modes views replay shots opening repeat break` 可复查袋角、网兜和回放。脚本在中袋母球和角袋 10 号球两次实打中按 `R`，依次使用 `F`、`V`、速度控制和退出键。每个物理步都检查该杆回放的球位、旋转和可见性，包括整架开球及母球复位前的最后一步。回放动图和原尺寸关键帧保存在 `target/visual-qa/pockets`。

在 Windows 上运行 `python tools/visual_qa/run.py . spin --modes spin spin-demo` 可验证三支球杆的中心、高右塞、低左塞、极限打点、拉杆、送杆与设置界面。截图保存在 `target/visual-qa/spin`。`spin` 会按住 `E` 连续画两个八字，检查镜头锁定与打点回中，并在 `spin.log` 记录帧时间。`spin-demo` 单独在自由开局中从高右塞移到低左塞，再松开 `E` 并用 `S` 开球，按 25 帧/秒导出 5 秒的 `tip.webp`。

在 Windows 上运行 `python tools/visual_qa/run.py . free --modes free` 可用默认开局验证左键缩放、`M` 移母球、`O` 俯视摆球、进球后取回号码球、台心被占时自动放回母球和 `F3` 打乱号码球。截图保存在 `target/visual-qa/free`。

在 Windows 上运行 `python tools/visual_qa/run.py . after` 可复现画质验收，需要 Python 3.10+ 和 Pillow。工具在 `target/visual-qa` 中装配单独的 Release 验收程序，使用游戏本身的输入、相机、渲染和仿真系统。它依次抓取杆后、俯视、中袋、角袋、低侧、顺逆绒向，号码球、母球、三支球杆、设置、开球和散球机位，记录慢移镜头与滚动，并核对五种出杆的碰撞和入袋事实。比较两个版本时，可将第一个参数指向保存的旧工作区，用不同标签分别保存输出。

运行 `python tools/visual_qa/run.py . feel --modes calibrate break views motion shots bench` 可再验证两条操作流程。`calibrate` 在碰库测试中按 `T`，停稳后用 `F2` 把库边回弹从 0.810 调到 0.790，保存后由脚本恢复相同球形重打。`break` 通过 `Shift + T` 开球并检查整架接触和停稳。测试专用球形和设置文件都保存在隔离的验收目录中。

性能采样使用 1920 × 1080 的隐藏渲染窗口，关闭垂直同步，预热 8 秒，再连续采样 30 秒。脚本在瞄准、运杆和滚动过程中记录相邻帧的实际时间间隔，采样阶段单独运行。用 `perf.json` 查看 P95、P99 和平均帧率，`frame-ms.csv` 保留原始样本。

本轮[写实画面对照与性能报告](docs/visual-review/studio.md)使用 23 个固定机位。分别用 `studio-before` 和 `studio-after` 标签运行 `tools/visual_qa/run.py` 的 `views` 模式后，打开 [本地对比页](tools/visual_qa/studio.html) 即可拖动分界线对照原始 PNG。`--keep-native` 额外保存未经缩放的动画帧。

- `switch` 抓取第一次按 `O` 到返回杆后的 24 张连续画面，检查切换时台面是否完整。
- `opening`、`repeat`、`break` 分别在直接开局、脚本复位和切换球形后大力开球，逐个物理步写出球体状态。验收驱动只在隔离副本内记录这些数据。
- `bench16` 先预热杆后和俯视镜头，再测量整架开球与散球。Windows 上可用 `python -B tools/visual_qa/compare_studio.py --adapter "RTX 3050"` 交替测量已编译的两套验收程序。如果两版都有开球数据，脚本还会比较轨迹。结果保存在 `target/visual-qa/studio-bench`。

[早期树脂球对照（旧版灯具）](docs/visual-review/resin-phenolic.webp) · [材质实现、素材来源和验证记录](docs/visual-review/resin-phenolic.md)。两列均为本工程的渲染画面，使用相同的球形、机位、灯光和曝光。[前一轮母球与 1 号球对照](docs/visual-review/resin-finish.webp)。[上一轮的库边与球体对照](docs/visual-review/q8-rail-resin.webp)

上一轮 Q8 调整在 RTX 3050 Laptop GPU、Vulkan 驱动 595.97 上测得的平均帧率分别为 48.6 和 27.3 FPS，P95 帧时间分别为 22.32 和 42.04 ms。两次运行的整卡利用率中位数均为 99%。[整桌与袋口同机位对照](docs/visual-review/q8-8848.webp) · [台呢顺逆绒向对照](docs/visual-review/q8-8848-nap.webp) · [1080p 采样记录](docs/visual-review/q8-8848-1080p.json)

更早的训练室优化记录保存在这里。[当时的性能数据](docs/visual-review/windows-1080p.json) · [五组同机位对照](docs/visual-review/comparison.webp) · [中袋慢进连续画面](docs/visual-review/slow-pocket.webp)
