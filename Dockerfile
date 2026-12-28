# syntax=docker/dockerfile:1
FROM rust:1-bookworm AS build
ARG TARGETARCH
RUN apt-get update && apt-get install -y --no-install-recommends \
    cmake clang libclang-dev ninja-build $(if [ "$TARGETARCH" = amd64 ]; then printf nasm; fi) \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /build
# The libraries take most of the time, so they get a layer that survives code changes.
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && touch src/lib.rs && echo 'fn main() {}' > src/main.rs \
    && cargo build --locked --release && rm -r src
COPY src/ src/
COPY admin-ui/ admin-ui/
COPY public/ public/
COPY assets/ assets/
# Without touch, cargo can take the empty files above for the newer ones.
RUN touch src/lib.rs src/main.rs && cargo build --locked --release && cp target/release/mypay /mypay

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
    chromium fonts-noto-core ca-certificates tzdata \
    && rm -rf /var/lib/apt/lists/*
# Reachable from outside the container; docker-compose.yml decides from where.
# The key must outlive the container, and not lie next to the config.yml that it opens.
ENV CHROME_PATH=/usr/bin/chromium MYPAY_HOST=0.0.0.0 MYPAY_KEY_FILE=/app/.browser-data/config.key
WORKDIR /app
COPY --from=build /mypay /usr/local/bin/mypay
COPY LICENSE ./
COPY --chmod=755 scripts/docker-entrypoint.sh /usr/local/bin/
HEALTHCHECK CMD ["mypay", "healthcheck"]
ENTRYPOINT ["docker-entrypoint.sh"]
CMD ["mypay"]
