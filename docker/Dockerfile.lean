FROM debian:bookworm-slim
ARG LEAN_DIST
ADD toolchain.tar.zst /opt/
RUN ln -s "/opt/$LEAN_DIST" /opt/lean && /opt/lean/bin/lean --version
USER 65534:65534
WORKDIR /tmp
ENTRYPOINT ["/opt/lean/bin/lean"]
