# syntax=docker/dockerfile:1.7
FROM rust:1-slim-trixie AS build
WORKDIR /src
# wasm-bindgen-cli at the version crates/uwudocs-wasm pins, for the web interface's crypto.
ADD --checksum=sha256:9687f3bb551b9f66f37ed32a40d7913a00f7962db653054e56857bc306c3227f \
    https://github.com/wasm-bindgen/wasm-bindgen/releases/download/0.2.130/wasm-bindgen-0.2.130-x86_64-unknown-linux-musl.tar.gz /tmp/wasm-bindgen.tgz
RUN tar xzf /tmp/wasm-bindgen.tgz -C /usr/local/bin --strip-components 1 wasm-bindgen-0.2.130-x86_64-unknown-linux-musl/wasm-bindgen
# CharLS (JPEG-LS pictures in DICOM) is C++.
RUN apt-get update && apt-get install -y --no-install-recommends g++ cmake make && rm -rf /var/lib/apt/lists/*
COPY . .
# Which state of the repository this is, for the version shown and the search for updates; set by CI.
ARG UWUDOCS_GIT_SHA=""
ARG UWUDOCS_RELEASE=""
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    touch crates/*/src/lib.rs crates/*/src/main.rs; \
    rustup target add wasm32-unknown-unknown \
 && cargo build --release --locked -p uwudocs-server -p uwudocs-agent \
 && cp target/release/uwudocs-server target/release/uwudocs-agent /usr/local/bin/ \
 && CARGO_PROFILE_RELEASE_STRIP=false cargo build --release --locked --target wasm32-unknown-unknown -p uwudocs-wasm \
 && wasm-bindgen --target web --out-dir /wasm target/wasm32-unknown-unknown/release/uwudocs_wasm.wasm

# The web interface (web/), with the WebAssembly from above.
FROM node:24-trixie-slim AS web
WORKDIR /web
COPY web/package.json web/pnpm-lock.yaml web/pnpm-workspace.yaml ./
RUN --mount=type=cache,target=/root/.local/share/pnpm/store \
    corepack enable && pnpm install --frozen-lockfile
COPY web/ ./
COPY --from=build /wasm src/wasm
RUN pnpm build

# Debian, not distroless: LibreOffice loads its libraries with dlopen, so copying what ldd lists
# does not work. Tesseract (German + English, plus OSD for page orientation), Poppler's
# pdftotext/pdftoppm, and LibreOffice without GUI for showing Office files as PDF.
FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
RUN apt-get update \
 && apt-get install -y --no-install-recommends tesseract-ocr tesseract-ocr-deu tesseract-ocr-eng tesseract-ocr-osd \
      poppler-utils dcmtk libstdc++6 libtiff-tools \
      libheif-examples libheif-plugin-libde265 libheif-plugin-aomdec libreoffice-writer-nogui libreoffice-calc-nogui libreoffice-impress-nogui \
      fonts-dejavu-core fonts-liberation2 \
 && rm -rf /var/lib/apt/lists/* \
 && tesseract --list-langs \
 && install -d -o 10001 -g 10001 /data
COPY --from=build --chmod=755 /usr/local/bin/uwudocs-server /usr/local/bin/uwudocs-agent /usr/local/bin/
COPY --from=web /web/dist /web
# Runs on the server, not in here: installs updates asked for in the web interface.
COPY --chmod=755 deploy/uwudocs-host.sh /usr/local/share/uwudocs-host.sh
USER 10001:10001
ENV UWUDOCS_DATA_DIR=/data HOME=/data UWUDOCS_WEB_DIR=/web
VOLUME /data
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=10s --start-period=10s CMD ["/usr/local/bin/uwudocs-server", "health"]
ENTRYPOINT ["/usr/local/bin/uwudocs-server"]
CMD ["serve"]
