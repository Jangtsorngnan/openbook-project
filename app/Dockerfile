FROM python:3.13-slim
WORKDIR /opt/obl
ENV PYTHONDONTWRITEBYTECODE=1 PYTHONUNBUFFERED=1
COPY requirements.txt ./
RUN pip install --no-cache-dir -r requirements.txt && useradd --create-home reader && mkdir data && chown reader:reader data
COPY app.py library.py ./
COPY core ./core
COPY web ./web
COPY demo ./demo
USER reader
EXPOSE 8787
CMD ["python","library.py","serve","--host","0.0.0.0","--site-only"]
