# 文库与书架

公共书架找书，星号留下书目，下载后才在「本地」读到副本。

- **订阅**　在任一书架打开「更多」添加书源。自加来源标「非官方」，两边共用。订阅 OpenBook 目录不下载整库。
- **收藏**　在「私人 → 收藏夹」找回星标，未下载的书会标明状态。书目留在当前浏览器，封面可能需要联网。
- **整理**　在「私人 → 本地」点「归类」，输入 `哲学/德国古典哲学` 可建两层文件夹。也能按作者、原文语言分组，一键展开或收起。分类只保存在当前浏览器，不移动硬盘文件。
- **导入**　在「私人 → 更多 → 导入与订阅 → 从文库导入」贴链接或选择文件，读预览，再存到本地书库或下载 ZIP。每次一份作品或诗集，单文件上限 8 MB。
- **翻译**　打开本地书，点「仅原文」，确认目录和目标语言，复制指令给能访问书库的 Agent。按 [Skill](../Skill/SKILL.md) 完成后刷新书架。浏览器只显示书库名和相对目录，下载的 ZIP 需要先导入书库或解压。

## 已支持的书源

| 语言 | 样本 | 导入方式 |
| --- | --- | --- |
| 中文 | [维基文库《陋室銘》](https://zh.wikisource.org/wiki/陋室銘) | 贴正文或明确的同作品直属章节目录链接 |
| 中文 | [Chinese Poetry 全唐诗](https://github.com/chinese-poetry/chinese-poetry/blob/master/全唐诗/poet.tang.0.json) | 贴 GitHub 文件链接或选 JSON |
| 日文 | [维基文库《羅生門》](https://ja.wikisource.org/wiki/羅生門) | 贴正文或明确的同作品直属章节目录链接 |
| 日文 | [青空文庫《走れメロス》](https://www.aozora.gr.jp/cards/000035/card1567.html) | 选择下载的 XHTML、TXT 或单正文 ZIP，兼容 Shift_JIS |
| 德文 | [古登堡《浮士德》](https://www.gutenberg.org/ebooks/2229) | 选择下载的 UTF-8 TXT 或 HTML |
| 德文 | [德国文本档案馆《Das Sündkind》](https://github.com/deutschestextarchiv/nschatz_deu/blob/main/data/Anzengruber_Das_Suendkind.xml) | 贴 GitHub 文件链接或选 TEI XML |

普通 UTF-8 TXT 按段落导入，标「未清洗」。识别出文库结构的书标「程序初洗」，长文自动分段装入章节。请保留下载原件，注音、脚注、插图、页码及原章序可能不完整。仅复制指令，不启动模型或上传书稿。

## 其他找书入口

以下网站可查找书目或版本，不能直接当作 OpenBook 订阅地址。

| 来源 | 适合找什么 | 接入建议 |
| --- | --- | --- |
| [Perseus 希腊文](https://github.com/PerseusDL/canonical-greekLit) · [拉丁文](https://github.com/PerseusDL/canonical-latinLit) | 古典哲学、史诗 | 按 XML 中的卷、节编号关联原典和译本 |
| [Standard Ebooks](https://standardebooks.org/feeds) | 精排英文经典 | 适合做 EPUB 导入，使用目录前确认订阅条件 |
| [中国哲学书电子化计划](https://ctext.org/digital-humanities/ens) | 中文古籍、思想史 | 用于查篇章和比对版本，按接口许可取用 |
| [书格](https://www.shuge.org/) | 古籍善本、版画 | 优先对照原页，影印本另需文字识别和校对 |
| [法国国家图书馆 Gallica](https://gallica.bnf.fr/accueil/fr/html/conditions-dutilisation-de-gallica) | 法文旧刊、历史版本 | 核对扫描页、可用文字和单项利用条件 |

原作、译本、校注与图片分别核对。只有公版或获准公开的材料才进公共分仓。

<details>
<summary>如何接入另一家文库</summary>

1. 书目用来找书。支持 OpenBook 目录的 Git 或 HTTP 来源走现有订阅。外部作品链接由[文库适配模块](../app/web/text-sources.js)识别，[格式解析](../app/web/text-formats.js)只输出元数据与纯文本段落，网络取文、文件保存和阅读界面独立。
2. 维基文库由浏览器调用 [MediaWiki 解析接口](https://www.mediawiki.org/wiki/API:Parsing_wikitext)，按[跨域规则](https://www.mediawiki.org/wiki/API:Cross-site_requests)读取。正文页保留原链接、修订号和许可提示；纯链接目录仅跟随同站同作品直属章节（最多24篇，累计8MB，16秒总期限），按原目录顺序组书，各页修订号保留在本地书目及ZIP，失败不保存半成品。不递归跟随复杂目录；表格、插图和脚注仍需另行核对。
3. [书库模块](../app/web/browser-library.js)统一保存分章 JSON 或打包 ZIP。没有译文也能读，之后可按 [Skill](../Skill/SKILL.md) 补译。发布另走审核，不自动上传。
4. 站内多版本使用站内书目 `book.json` 的 `published_editions` 明确列出开放版次。默认版本不变，读者在「版本」切换。私人目录中存在的其他版次不会自动上架。

</details>
