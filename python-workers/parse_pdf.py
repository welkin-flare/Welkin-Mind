import sys
import json
from pathlib import Path

def extract_pdf(pdf_path: str):
    path = Path(pdf_path)
    if not path.exists():
        return {"ok": False, "error": f"文件不存在: {pdf_path}"}

    text_chunks = []
    page_count = 0

    # 优先尝试 pdfplumber（你架构图中指定的工具）
    try:
        import pdfplumber
        with pdfplumber.open(path) as pdf:
            page_count = len(pdf.pages)
            # 提取前 6 页核心内容（覆盖标题、摘要、引言、方法与实验结果，适配 3B 模型上下文）
            for i, page in enumerate(pdf.pages[:6]):
                txt = page.extract_text() or ""
                if txt.strip():
                    text_chunks.append(f"--- Page {i+1} ---\n{txt.strip()}")
    except ImportError:
        # 备用尝试 PyMuPDF (fitz)
        try:
            import fitz
            doc = fitz.open(path)
            page_count = len(doc)
            for i in range(min(6, page_count)):
                txt = doc[i].get_text("text") or ""
                if txt.strip():
                    text_chunks.append(f"--- Page {i+1} ---\n{txt.strip()}")
        except ImportError:
            return {
                "ok": False,
                "error_code": "missing_dependency",
                "error": "未安装 pdfplumber 或 pymupdf，请在当前 conda 环境中运行: pip install pdfplumber"
            }

    full_text = "\n\n".join(text_chunks)
    # 截取前 12000 字符，既保留核心信息又防止 3B 本地模型推理过慢
    return {
        "ok": True,
        "filename": path.stem,
        "page_count": page_count,
        "extracted_text": full_text[:12000]
    }

if __name__ == "__main__":
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    if hasattr(sys.stderr, "reconfigure"):
        sys.stderr.reconfigure(encoding="utf-8", errors="replace")
    if len(sys.argv) < 2:
        print(json.dumps({"ok": False, "error": "缺少 PDF 路径参数"}, ensure_ascii=False))
        sys.exit(1)
    result = extract_pdf(sys.argv[1])
    print(json.dumps(result, ensure_ascii=False))
