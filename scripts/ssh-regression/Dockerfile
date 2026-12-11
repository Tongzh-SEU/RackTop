FROM public.ecr.aws/docker/library/python:3.10-slim
RUN apt-get update && apt-get install -y --no-install-recommends openssh-server && rm -rf /var/lib/apt/lists/*
RUN useradd -m -s /bin/sh tester && passwd -d tester && mkdir -p /run/sshd /fixture && chown tester:tester /fixture
USER tester
WORKDIR /fixture
RUN ssh-keygen -q -t ed25519 -N '' -f host_key && ssh-keygen -q -t ed25519 -N '' -f client_key && cp client_key.pub authorized_keys
RUN printf 'Port 2222\nListenAddress 0.0.0.0\nHostKey /fixture/host_key\nPidFile /fixture/sshd.pid\nAuthorizedKeysFile /fixture/authorized_keys\nStrictModes no\nUsePAM no\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nPermitEmptyPasswords no\nAllowUsers tester\nLogLevel ERROR\nMaxStartups 100:30:200\n' > /fixture/sshd_config
EXPOSE 2222
CMD ["/usr/sbin/sshd", "-D", "-e", "-f", "/fixture/sshd_config"]
