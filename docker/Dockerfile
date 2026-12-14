# syntax=docker/dockerfile:1.7
FROM rust:1-slim-trixie AS build
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    touch crates/*/src/lib.rs crates/*/src/main.rs; \
    cargo build --release --locked -p uwudocs-server \
 && cp target/release/uwudocs-server /usr/local/bin/uwudocs-server

# Tesseract (German + English) and Poppler's pdftotext/pdftoppm, with the libraries they need that
# distroless lacks, gathered under /tools at their real paths. Same approach as UwUMail Server.
FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0 AS tools
RUN apt-get update \
 && apt-get install -y --no-install-recommends tesseract-ocr tesseract-ocr-deu tesseract-ocr-eng poppler-utils \
 && rm -rf /var/lib/apt/lists/* \
 && mkdir -p /tools/usr/bin /tools/usr/share/tesseract-ocr \
 && cp /usr/bin/tesseract /usr/bin/pdftotext /usr/bin/pdftoppm /tools/usr/bin/ \
 && cp -r /usr/share/tesseract-ocr/5 /tools/usr/share/tesseract-ocr/ \
 && rm /tools/usr/share/tesseract-ocr/5/tessdata/osd.traineddata \
 && for bin in /usr/bin/tesseract /usr/bin/pdftotext /usr/bin/pdftoppm; do \
      ldd "$bin" | awk '$2 == "=>" && $3 ~ /^\// { print $3 }'; \
    done | sort -u | while read -r lib; do \
      case "$(basename "$lib")" in libc.so*|libm.so*|ld-linux*|libgcc_s.so*|libstdc++.so*) continue ;; esac; \
      dir="/tools$(readlink -f "$(dirname "$lib")")"; mkdir -p "$dir"; cp -L "$lib" "$dir/"; \
    done \
 && /tools/usr/bin/tesseract --list-langs

FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0 AS prep
COPY --from=build /usr/local/bin/uwudocs-server /usr/local/bin/uwudocs-server
RUN chmod 755 /usr/local/bin/uwudocs-server && install -d -o 10001 -g 10001 /data

# Distroless: no shell, no package manager. Same base as UwUMail Server.
FROM gcr.io/distroless/cc-debian13@sha256:d3060f1f46d2e4b2e11b5dfc1244df4402ec9f3e3cc2ecca5eae6bd1ee76890a
COPY --from=prep /usr/local/bin/uwudocs-server /usr/local/bin/uwudocs-server
COPY --from=prep --chown=10001:10001 /data /data
COPY --from=tools /tools/ /
USER 10001:10001
ENV UWUDOCS_DATA_DIR=/data HOME=/data
VOLUME /data
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=10s --start-period=10s CMD ["/usr/local/bin/uwudocs-server", "health"]
ENTRYPOINT ["/usr/local/bin/uwudocs-server"]
CMD ["serve"]
