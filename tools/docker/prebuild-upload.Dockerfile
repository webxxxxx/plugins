FROM python:3.12-slim

RUN apt-get update \
    && apt-get install -y --no-install-recommends bash ca-certificates curl git \
    && rm -rf /var/lib/apt/lists/* \
    && python -m pip install --no-cache-dir --disable-pip-version-check 'qiniu==7.18.0'

WORKDIR /opt/prebuild-upload
COPY skills/qiniu-prebuild/scripts/qiniu_prebuild.py /opt/prebuild-upload/qiniu_prebuild.py
COPY skills/qiniu-prebuild/scripts/prebuild_upload.py /opt/prebuild-upload/prebuild_upload.py

ENTRYPOINT ["python3", "/opt/prebuild-upload/prebuild_upload.py", "--mode", "githubci"]
