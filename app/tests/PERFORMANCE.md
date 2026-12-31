# 搜索性能基准 / Search performance baseline

本基准随 0.2.1-dev.12 候选整合（初始样本基于 dev.11 `41740d`），只添加可重复测量工具，不改搜索算法，不需要真实或私人书库。

```sh
cd app
cargo test --release --locked --test perf_search -- --ignored --nocapture --test-threads=1
cargo build --release --locked
cd ..
python app/tests/perf_search_http.py --rust-bin app/target/release/openbook-server --concurrency 1,5
```

普通 Linux x64 CI 在 release 构建后只跑 10 本离线 smoke，并保存 JSON Lines artifact。独立的 Search performance baseline 工作流在新增/变更 benchmark 时或手动启动，保存完整 metadata 日志、HTTP JSON Lines、commit、CPU/内存、Rust 版本和磁盘类型；若超时或出错保留已有输出，不输出虚构数据。不要给普通 correctness CI 加机器相关的绝对耗时断言。小设备可先试 `--books 10,100 --samples 11`，完整轮次加 `--concurrency 1,5`。普通 CI 可先用 `--books 10 --chapters 2 --blocks 8 --samples 10 --concurrency 1,5` 做不联网 smoke；此轮仅确认命中、进程启停与指标格式，不设耗时门槛。测试只绑定 localhost，合成书稿自动清理，不使用 AI/向量服务。

- `perf_search.rs` 实际调用 `ExactSearchEngine::search`，100、1,000、10,000、100,000 条内存书目。单一 title 命中、作者和标签多结果、零命中；每项首查和 31 次重复查询，P50/P95/max，Linux RSS 和进程 HWM。全量书目渲染/HTTP 扫目录、JSON 序列化不在这一层。
- `perf_search_http.py` 实际二进制及 `/api/search` 端到端，10/100/500 本、每本 8 章、每章 24 个双语段落，500 本共 96,000 段。分别测标题、作者、标签、正文最后位置命中与全库零命中。报告输入 JSON 字节数，进程启动至 HTTP ready、每个模式首次响应、重复 P50/P95/max、响应尺寸和 RSS。默认单并发，可通过 `--concurrency 1,5` 对同一查询执行独立 HTTP 连接的闭环并发，每档 31 个请求（总量而非每 worker 数），校验每次命中并报告整批墙钟时间和 RPS，RPS 包含客户端调度、读取和验证开销。首次响应为并发批次前单独一次查询；首次查询并不是 OS 级冷磁盘，内存 HWM 为进程启动以来的累计峰值。
- `--proxy-samples 5` 另测同一个真实官方目录：服务器代理 vs 客户端直接 HTTPS，逐对校验返回内容 SHA-256 一致。这个结果包含连接/DNS/网络波动，不是纯代理 CPU 耗时；默认关闭，公网不可达时记失败，不输出虚构延时。单一目录传输上限和并发、分片等压力需专项再测。

## 源码观察（不是实测数值）

`get_search` 在每个请求收集可见书目；私人本机目录及站内书目均可能有文件系统扫描，`local_summary` 还会判断语言和实际可读译本。`ExactSearchEngine::search` 的书名/作者/标签循环为线性；正文/all 则解析所有符合权限与筛选的书章及译文并在最多两个线程中扫描。该引擎只缓存单请求内的版本映射；不能简单假定温查询有跨请求缓存。命中的书目列表本身不受正文 `limit` 限制，热门标签的返回 JSON 也需要检查。

建议先将结果拆为目录 I/O、纯书目匹配、JSON 结果尺寸、正文解析四部分：若只书目访问过慢，优先复用来源目录的轻量缓存并对匹配结果分页；官方与各独立仓库保留分仓/独立索引版本，由仓库自身生成并发布可选只读分片索引，按来源 ID 与 rev 复用，失败回退目录/本地；正文按用户已有本地书或明确获取的来源建立增量派生索引，变更仅重建受影响书章，保留反向权限判定。SQL/FTS 是否引入应由目标低配机实测决定，不要求服务器数据库成为新的单点，不把私人全文上传，不重复下载整库。跨源结果合并须保留 canonical 来源与书籍 ID，索引作缓存而非书稿真本。

本轮执行环境无 Rust 工具链且无已编译候选服务器，未获得真实 P95、RSS、冷启动、代理公网测值；只验证了 benchmark 脚本语法、合成夹具及本机模拟 HTTP 并发统计、错误命中拒绝；模拟服务器结果不是 Rust 性能测量。本文件不是通过性能验收的声明。

## Web 公共目录优化（dev.25）

从包含基准提交的仓库根目录运行 `node app/tests/perf_public_catalog.cjs <对照提交>`（默认 0f0a9e4）。同机 ABBA 排列、每组24次，8,000册目录约2.32MB、1,200章清单共2,401份文件；模拟数据验证了目录、章序、版次和末章读取，非真实设备或网络。执行者两轮目录P50 85.68→51.75ms、72.56→43.26ms；清单16.35→14.96ms、17.24→15.82ms。独立验收复测目录114.85→60.23ms、清单21.81→18.66ms。完整性能待办仍保留。
