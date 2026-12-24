<p align="center"><img src="app/web/icon.svg" width="88" height="88" alt=""></p>
<h1 align="center">OpenBook Project</h1>
<p align="center">打开一本书，读译文，随时对照原文。不满意译文？我们一起来改。</p>
<p align="center">
  <a href="https://github.com/Jangtsorngnan/openbook-project/actions"><strong>下载程序</strong></a>
  · <a href="https://github.com/Jangtsorngnan/openbook-public-library">公版书库</a>
  · <a href="Skill/SKILL.md">Skill</a>
  · <a href="https://github.com/Jangtsorngnan/openbook-project/archive/refs/heads/main.zip">源码</a>
</p>

源于我的外文阅读经验。我设计了翻译 Skill，借助 AI Agent 与 ChatGPT 实现：打开即可读，随时对照原文、校订译文。

<p align="center"><img src="docs/screenshots/bookshelf.png" width="80%" alt="真实公版书架，封面、书名、作者与原译语言"></p>
<details>
<summary>更多展示</summary>
<p align="center"><img src="docs/screenshots/workbench.png" width="80%" alt="划选译文词句，右侧近似定位对应原文"></p>
<p align="center">选中文字，定位原文。</p>
<p align="center"><img src="docs/screenshots/mobile-reading.png" width="32%" alt="手机网页端纯读模式"><img src="docs/screenshots/word-cover.png" width="32%" alt="真实公版书《克苏鲁的呼唤》的 Word 扉页"></p>
<p align="center">手机阅读 · Word 成书</p>
</details>

## 开始使用

1. **下载程序**：Windows 从 Actions 下载最新构建（需登录 GitHub），解压双击「启动.bat」。[安装说明](app/RELEASE.md)
2. **找书（可选）**：程序内置示例书。桌面在「公共」书架、手机在「公共书库」浏览 GitHub 公版目录，也可添加其他书库；下载的书进入私人书架。[部署与书库选择](app/README.md)
3. **制作译本（可选）**：让自己的 Agent 读取本项目 [Skill](Skill/SKILL.md)，即可按统一格式整理、翻译和校订书籍。

## 书库如何运作

读书、翻译和校订都可以留在自己的设备上。想分享时，再通过 Git 仓库贡献书稿；官方书库收录公版书，也支持订阅独立维护的书库。官网可以从 Git 仓库重新部署；即使暂时没有官网，本地阅读器也能独立使用，仍可订阅书库与贡献。

[公版目录](https://github.com/Jangtsorngnan/openbook-public-library/blob/main/catalog.json) · [贡献指南](CONTRIBUTING.md) · [进度](TODO.md)

当前开发版：0.2.1-dev.7 · [旧预览版下载](https://github.com/Jangtsorngnan/openbook-project/releases/tag/v0.2.0-dev.7)

项目许可：[MITNC-1.0](LICENSE)。

<p align="center">
  <a href="https://github.com/Jangtsorngnan"><img src="docs/owner-profile.svg" width="136" alt="Jangtsorngnan"></a>
  <img src="docs/along-profile.svg" width="136" alt="ChatGPT 阿龙">
  <a href="https://github.com/Virginids-Cavendish"><img src="docs/contributor-profile.svg" width="136" alt="Virginids-Cavendish"></a>
</p>
