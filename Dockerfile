# The release workflow puts the static Linux builds in out/. Nothing else is needed at run time.
FROM scratch
ARG TARGETARCH
LABEL io.modelcontextprotocol.server.name="io.github.draconitic-labs/colchis" \
      org.opencontainers.image.source="https://github.com/draconitic-labs/colchis" \
      org.opencontainers.image.description="Reads web pages and PDFs as Markdown, searches inside sites you name, and fetches typed records from 44 public data sources." \
      org.opencontainers.image.licenses="MIT"
COPY out/docker/$TARGETARCH/colchis /colchis
COPY --chown=65532:65532 out/docker/data /data
ENV COLCHIS_DATA=/data
USER 65532:65532
ENTRYPOINT ["/colchis"]
CMD ["mcp"]
