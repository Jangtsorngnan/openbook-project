# 开放书库交换格式 0.1

一个文件夹对应一本书。最小可用示例见 [demo](demo/)。任何 Agent 或脚本都可以生成下列文件。

~~~text
我的书/
  数据/
    项目.json
    原文/C001.json
    译文/zh/V1/C001.json
    译文/zh/V2/C001.json
    译文/ja/JA1/C001.json
    资源/plate.png
~~~

原文采用 UTF-8 JSON 数组，也接受含 blocks 数组的对象，可附整数 order 和章节 title。文件名用 C001、C002 这样补零排序。段号在书内唯一，所有译本沿用。标题用 heading，正文用 paragraph，另支持 quote、list、table、caption、note、figure、gap。复杂表格只显示其文本。图块 asset 路径相对于书目录，图片放在 数据/资源 内。

~~~json
[{"id":"C001-B0001","kind":"heading","level":1,"text":"A Letter"},{"id":"C001-B0002","kind":"paragraph","text":"It rains."}]
~~~

译本用同名文件，格式为段号到译文的映射。

~~~json
{"C001-B0001":"一封信","C001-B0002":"下雨了。"}
~~~

直读书库可在同一本书内切换多个译本。导入站内副本时每次选一个译本，其他版次可另行导入。缺译段显示原文。注码请保留 [^编号] 及其位置和顺序。本版保留原始注码，未做跨章注释跳转。导入时报告旧稿注码差异，不改原稿。编辑时会检查被改段落的注码。术语库、进度、清洗材料和交付文件都不参与站内单版导入。

## 书架与版次

本机项目可在 数据/项目.json 写 title、author、start 和默认 edition。书架优先使用 数据/资源/封面.jpg，也接受同名 png、webp、jpeg 和静态 svg。建议竖版 8∶11。同名多图按 svg、jpg、png、webp、jpeg 依次选取。无标准封面时，兼容 `数据/资源/原文/{图片,images}/cover.{jpg,jpeg,png,webp}`，发布副本使用标准名称。缺图时根据正标题生成固定配色和图案，不随排序变化。

新译本用 `数据/译文/<语言>/<版次ID>/`。语言目录使用小写 BCP 47 标签（如 `zh-hant`），未知用 `und`。版次 ID 在整本书内唯一。不同语言的译本可以同名，必须分配不同 ID。默认 `edition`、API、进度、改稿和继承记录都用版次 ID，如 `V2`。

平铺目录须先迁移。按[迁移说明](../Skill/操作建议.md#旧书与盘点)整理时保留书号、版次 ID、章名与段号，同一版只保留一个路径。

数字版有两种：存在 `数据/参考/版本继承/<版次>.json` 时，该版是独立快照，只读本版，空译不从旧版补回；无此标记的数字版才按段向更早的同语言数字版回退。命名版独立读取。本机个人改图保存在浏览器中，不写回原图。


### 书目语言

`数据/项目.json` 中的 `source_language` 表示原文；`target_language` 是默认译文语言，`edition_languages` 按版次 ID 指定语言，与语言目录一致。未知语言不展示。只继承同语言的数字版本。站内单版导入仅保留该版语言。

~~~json
{"source_language":"en","target_language":"zh","edition":"V2","edition_languages":{"V1":"zh","V2":"zh","JA1":"ja"}}
~~~

`/api/books` 每项及 `/api/book/{key}` 都提供 `source_language`（字符串或 null）、`translation_languages`（实际可读译文语言去重数组）、`edition_languages`（现存译本的已知语言映射）。空稿可保留版次和语言映射，但不计入可读语言数组；只有原文时合成的兼容版次 V1 不算译本。旧版客户端可忽略新字段。


### 可选书目说明

仍写在 `数据/项目.json`，不新增目录、不升级 schema；旧书缺字段时照常读取。

- `description`（字符串）：作品简介。
- `source_edition`（对象）：实际原文底本，允许 `title`、`editor`、`publisher`、`year`、`pages`、`source_url`、`isbn`、`description`。
- `edition_metadata`（对象）：以版次 ID 为键，各版允许 `title`、`translator`、`description`、`coverage`、`year`、`isbn`。不继承其他版的元数据，单版导入和发布只保留所选版的信息。
- `reference_editions`（数组）：参考出版版本，独立于实际底本和译本，允许 `title`、`author`、`editor`、`translator`、`publisher`、`year`、`pages`、`isbn`、`source_url`、`description`、`language`（语言码）。最多 20 条。

`year` 为 1—9999 整数，其他字段为字符串。简介、收录范围最多 2000 字，其他文本最多 300 字（`source_url` 最多 2048 字，仅无查询参数、鉴权信息及私有主机的 HTTP(S) 书源链接）。ISBN-10/13 需通过校验，发布时去除空格和连字符，未知或未正式分配则省略；不能将底本或参考本 ISBN 当作作品或新译本的号码。所有字段均可选，无效类型、空值和未定义字段不参与公开导出。书目说明应为可公开的文字。书架仍使用已有 ID 定位，不使用 ISBN 作为 ID。

## 私人离线书籍包

便携 ZIP 是单书文件夹的传递方式，不替代章节/译本 JSON，也不新建书目格式。顶层为一个书目录，内含原样 `数据/项目.json`、原文、全部实际译本、图片、可选术语库/进度/本书约定及版本继承标记，以及 `manifest.json`。清单沿用下节单书 `schema: 1` 的 `id`、`edition`、`chapters`、`bytes`、`files`，路径相对书目录；`files` 列明全部书文件及其长度、SHA-256，`bytes` 不含清单本身。裸书文件夹仍可读取；App 兼容旧普通 ZIP，但有清单时必须通过完整性校验。

ZIP 与单文件分别不超过 32 MiB，解压含清单总计不超过 160 MiB，最多 2,500 文件，清单最多 1 MiB。不包含应用账号、阅读记录、个人侧车草稿、工作批次和原始扫描件。解包只新增私人书库，不覆盖既有书、不自动上传；请勿将私人书包直接提交公共库。公开单版发布继续使用独立白名单，依赖旧版时需显式物化为独立快照（`publish_book.py --materialize`）。

## 公开书库目录和清单

发布书库时，使用 UTF-8 JSON。目录 `catalog.json` 声明 `schema: 1` 与 `books` 数组。每本书包含稳定且在当前目录唯一的 `id`、目录相对路径 `path`、`title`、清单文件总字节数 `bytes`，以及 `locator` 对象。定位信息的 `kind` 为 `repo-relative`，`manifest` 为 `<path>/manifest.json`，`sha256` 为清单原始文件内容的 SHA-256（小写十六进制）。目录可同时提供 `title_original`、`author`、`tags`、`source_language`、`target_language` 及 `translation_languages` 供浏览。可选 `description` 为作品简介折叠空白后最多 280 字的短摘要；具体底本、参考版本及 ISBN 只保存在单书元数据中。

目录可用 `cover` 标明相对书目录的封面路径，如 `数据/资源/封面.svg`。Web 仅预览该位置名为「封面」的 svg、png、jpg、jpeg、webp 文件，单张不超过 512 KiB。预览只作展示，缺失、超限或加载失败时用占位封面。获取整书时仍按清单校验所有文件。

每书清单同样声明 `schema: 1`，提供与目录一致的 `id`、`bytes`，以及默认 `edition`、`chapters`（原文章节 ID 数组）和 `files`。每个文件条目包含相对本书目录的 `path`、精确 `bytes` 和原始内容的 `sha256`。文件从 `数据/` 开始，包含阅读所需的项目元数据、原文章节、各译本和图片。路径使用 `/`，同一书内路径需唯一，避免大小写冲突。每次改动书稿时，先更新各文件的字节数和校验值，再更新目录内对应的清单校验值。可参考[公版总目录](https://github.com/Jangtsorngnan/openbook-public-library/blob/main/catalog.json)与[单书清单](https://github.com/Jangtsorngnan/openbook-public-library/blob/main/星之彩/manifest.json)。

每个目录上限 4 MiB、10,000 本书，较大的书库可拆成多个目录来源。每书清单上限 1 MiB，每个文件最多 32 MiB，每书合计最多 160 MiB、2,500 个文件。目录地址和书籍 ID 保持稳定，方便更新后接续阅读或恢复收藏。校验值用于验证下载文件与目录一致，公开授权与来源仍须按[贡献指南](../CONTRIBUTING.md)核对。

## 官方分仓根索引（可选）

官方公版仓可提供固定 HTTPS 原始文件 `https://raw.githubusercontent.com/jangtsorngnan/openbook-public-library/main/sources.json`。它只登记经审核的附加分仓，不复制书目目录或正文；内置公版 `catalog.json` 不受根索引替换。此协议不要求第三方部署者创建该文件。

~~~json
{
  "schema": 1,
  "revision": "rev-1",
  "sources": [
    {
      "id": "维护者计算的规范目录 URL 的 SHA-256 小写十六进制",
      "kind": "community",
      "name": "艺术分仓",
      "url": "https://books.example.org/catalog.json",
      "category": "艺术",
      "description": "独立维护的公版书",
      "status": "active"
    }
  ]
}
~~~

根索引限制 64 KiB、最多 31 个附加分仓；`revision` 为非空安全文件名式短标识（最多 120 字符），用于展示或核查版本。每条 `id` 必须是规范 HTTPS 原始 `catalog.json` URL 的 SHA-256；GitHub raw URL 的所有者和仓名小写。地址不含凭据、查询参数或片段；根索引不定义代理地址。名称最多 120 Unicode 字符，去除首尾空白后非空且 UTF-8 不超过 120 字节；分类、简介在根索引中必须为字符串（可为空），分别最多 40、160 Unicode 字符；三者均拒绝控制字符；旧站点数组可省略；`kind` 为 `official` 或 `community`，`status` 必须为 `active` 或 `disabled`。无效标识、重复 ID 或包含内置公版 ID 的根索引拒绝整体更新，不以损坏的数据覆盖最后有效缓存；停用项不出现在官方发现列表。

官网维护者配置优先（有效的空配置也生效）。若无配置或官网不可用，客户端尝试固定 Git 根索引，再退回最后成功验证的登记缓存；没有有效缓存时仍可使用内置公版目录。网页缓存标明时间，原生标明缓存状态；过时的附加来源只读取已缓存目录、已有私人副本，不自动从未经重新核实的来源获取新书。用户主动添加同一地址作为私人订阅不属于官方登记，不随官方停用删除；已下载副本和个人进度保持本地。

旧站点仍返回 `GET /api/public-sources` 的来源数组。新的响应可用 `X-OpenBook-Registry` 表示 `configured`（本站经审核配置）、`git`（有效 Git 根）、`cache`（已验证缓存）或 `builtin`（只保留内置来源）；缓存的 `X-OpenBook-Registry-Time` 为最近成功核验的 Unix 毫秒。成功配置/根索引优先；若后端 Git 根结果带有效获取时间，客户端保留该时间，不把重复读取当成更新。仅有后端缓存、Git 时间无效、其获取时间比本地已核验时间旧，或网站不可达时客户端可尝试固定 Git 根；失败再比较可信缓存时间，缺时间的后端结果仅以过时登记显示（不写入已验证时间缓存）。根索引或网站失联不允许私有数据上传，也不允许增加任意 URL 公网代理。
