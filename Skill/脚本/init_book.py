"""Create or complete a book project without overwriting existing files."""

import argparse
import json
from pathlib import Path


from book_layout import ROOT as WORKSPACE, SKILL, version_dir

TEMPLATE = SKILL / "示例"
DIRECTORIES = ("清洗", "数据/原文", "数据/资源/原文/图片", "交付")
PROGRESS_NAMES = ("数据/进度.md","进度.md", "项目进度.md", "工作进度.md", "润色交接.md")


def new_file(path, value):
    if path.is_symlink():
        return
    try:
        with path.open("x", encoding="utf-8", newline="\n") as stream:
            stream.write(value)
    except FileExistsError:
        if not path.is_file():
            raise


def initialize(project, title, source=None):
    if project == WORKSPACE or project in WORKSPACE.parents or project.is_relative_to(SKILL):
        raise ValueError("请指定一本书的目录，或用 --title 在「书库」下建立子目录")
    project.mkdir(parents=True, exist_ok=True)
    if not (project/"数据/原文").is_dir() and ((project/"译文").exists() or (project/"原文/清洗/章节").exists()):
        raise ValueError("检测到旧结构，请先用 library.py --book 检查并迁移")
    for name in DIRECTORIES:
        directory = project / name
        if not directory.resolve().is_relative_to(project):
            raise ValueError(f"{name} 指向别处，请直接使用该书实际目录")
        directory.mkdir(parents=True, exist_ok=True)
    new_file(project/"数据/术语库.json","[]\n")
    new_file(project/"数据/项目.json", json.dumps({"schema":2,"title":title,"author":"","public_tags":[],"source_language":"auto","target_language":"zh","edition_languages":{"V1":"zh"},"skip":[]},ensure_ascii=False,indent=2)+"\n")
    if not source:
        candidates = [f for folder in (project, project/"清洗", project/"数据/源文件")
                      for f in folder.glob("*") if f.is_file() and f.suffix.lower() in (".epub",".pdf",".docx",".txt")]
        if len(candidates) == 1:
            source = candidates[0]
    version_dir(project, "V1").mkdir(parents=True, exist_ok=True)
    progress = next((name for name in PROGRESS_NAMES if (project / name).is_file()), PROGRESS_NAMES[0])
    source_note = f"原文件位于 `{source}`。" if source else "原文件路径待补。"
    if progress == PROGRESS_NAMES[0]:
        text = (TEMPLATE / "进度.md").read_text(encoding="utf-8")
        text = text.replace("{{title}}", title).replace("{{source}}", source_note)
        new_file(project / progress, text)


def main():
    parser = argparse.ArgumentParser(description="建立或补齐一个文字书翻译项目")
    parser.add_argument("--title", help="书名。未指定目录时在「书库」下创建同名子目录")
    parser.add_argument("--project-dir", type=Path, help="用户指定的新目录或现有书项目")
    parser.add_argument("--source", type=Path, help="记录原文件路径")
    args = parser.parse_args()
    title = args.title.strip() if args.title else ""
    if args.project_dir is None:
        if not title or Path(title).name != title or title in {".", "..", "Skill", ".agents", ".codex_editor_jobs"}:
            parser.error("请输入书名，或用 --project-dir 指定目录")
        project = (WORKSPACE / title).resolve()
        if project.parent != WORKSPACE:
            parser.error("此书名已指向其他位置，请用 --project-dir 指定实际目录")
    else:
        project = args.project_dir.expanduser().resolve()
    source = args.source.expanduser().resolve() if args.source else None
    try:
        initialize(project, title or project.name, source)
    except (OSError, ValueError) as error:
        parser.exit(1, f"{error}\n")
    print(project)


if __name__ == "__main__":
    main()
