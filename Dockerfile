FROM rust:1-slim-trixie AS build
RUN apt-get update && apt-get install -y --no-install-recommends cmake g++ make musl-tools && rustup target add "$(uname -m)-unknown-linux-musl"
WORKDIR /src
COPY . .
RUN cd server && cargo build --release --locked --target "$(uname -m)-unknown-linux-musl" && cp target/*-unknown-linux-musl/release/hive /hive && mkdir /data

FROM scratch
LABEL org.opencontainers.image.source=https://github.com/VnKk8/QA-Hive-Mind org.opencontainers.image.licenses=MIT
COPY --from=build /hive /hive
COPY --from=build /etc/ssl/certs /etc/ssl/certs
COPY --from=build --chown=10001:10001 /data /data
USER 10001:10001
ENV HIVE_LISTEN=0.0.0.0:7420 HIVE_DATA=/data
VOLUME /data
EXPOSE 7420
HEALTHCHECK --interval=30s --timeout=5s CMD ["/hive", "health"]
ENTRYPOINT ["/hive"]
CMD ["serve"]
