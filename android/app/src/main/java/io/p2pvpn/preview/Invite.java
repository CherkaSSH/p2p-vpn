package io.p2pvpn.preview;

import java.nio.BufferUnderflowException;
import java.nio.ByteBuffer;
import java.nio.charset.CharacterCodingException;
import java.nio.charset.CharsetDecoder;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.Base64;

/** Reads the two positional postcard layouts in src/invite.rs. Never retains the wire data. */
final class Invite {
    static final int MAX_LENGTH = 256 * 1024;
    final String name, subnet;
    final int bootstrapCount;
    final boolean hub;

    Invite(String name, String subnet, int bootstrapCount, boolean hub) {
        this.name = name;
        this.subnet = subnet;
        this.bootstrapCount = bootstrapCount;
        this.hub = hub;
    }

    static Invite read(String token) {
        if (token.length() > MAX_LENGTH) throw new IllegalArgumentException();
        String body;
        if (token.regionMatches(true, 0, "dpvn:", 0, 5)) {
            int start = token.startsWith("//", 5) ? 7 : 5;
            int end = token.length();
            while (end > start && token.charAt(end - 1) == '/') end--;
            body = token.substring(start, end);
        } else if (token.startsWith("p2pvpn1:")) {
            body = token.substring(8);
        } else {
            throw new IllegalArgumentException();
        }
        if (body.isEmpty() || body.indexOf('=') >= 0) throw new IllegalArgumentException();
        // Java accepts nonzero trailing padding bits, unlike the desktop decoder.
        int last = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
                .indexOf(body.charAt(body.length() - 1));
        int remainder = body.length() % 4;
        if ((remainder == 2 && (last & 15) != 0) || (remainder == 3 && (last & 3) != 0)) {
            throw new IllegalArgumentException();
        }
        byte[] bytes = Base64.getUrlDecoder().decode(body);
        try {
            return new Reader(ByteBuffer.wrap(bytes)).metadata();
        } catch (BufferUnderflowException | CharacterCodingException e) {
            throw new IllegalArgumentException();
        } finally {
            Arrays.fill(bytes, (byte) 0);
        }
    }

    private static final class Reader {
        private final ByteBuffer in;
        private final CharsetDecoder utf8 = StandardCharsets.UTF_8.newDecoder();

        Reader(ByteBuffer in) {
            this.in = in;
        }

        Invite metadata() throws CharacterCodingException {
            int version = in.get();
            if (version != 1 && version != 2) throw new IllegalArgumentException();
            String name = string().toString().trim();
            if (!Network.validName(name)) throw new IllegalArgumentException();
            int nonzero = 0;
            for (int i = 0; i < 32; i++) nonzero |= in.get();
            if (nonzero == 0) throw new IllegalArgumentException();
            Network network = new Network(in.getInt(), in.get());
            int peers = number();
            for (int i = 0; i < peers; i++) {
                skip(32 + 4); // Endpoint ID and virtual IPv4 address.
                string(); // Hostname.
                strings(); // Relay URLs.
                for (int j = number(); j > 0; j--) {
                    int variant = number();
                    if (variant > 1) throw new IllegalArgumentException();
                    skip(variant == 0 ? 4 : 16);
                    if (number() > 65535) throw new IllegalArgumentException();
                }
            }
            strings(); // Custom relays.
            int hub = version == 2 ? in.get() : 0;
            if ((hub != 0 && hub != 1) || in.hasRemaining()) throw new IllegalArgumentException();
            return new Invite(name, network.toString(), peers, hub == 1);
        }

        // The entire token fits in 18 bits, so counts and ports need at most three bytes.
        private int number() {
            int value = 0;
            for (int shift = 0; shift <= 14; shift += 7) {
                int b = in.get() & 255;
                value |= (b & 127) << shift;
                if (b < 128) {
                    if (shift != 0 && b == 0) throw new IllegalArgumentException();
                    return value;
                }
            }
            throw new IllegalArgumentException();
        }

        private void skip(int length) {
            if (length > in.remaining()) throw new IllegalArgumentException();
            in.position(in.position() + length);
        }

        private CharSequence string() throws CharacterCodingException {
            int length = number();
            if (length == 0) return "";
            if (length > in.remaining()) throw new IllegalArgumentException();
            int end = in.limit();
            in.limit(in.position() + length);
            CharSequence decoded = utf8.decode(in);
            in.limit(end);
            return decoded;
        }

        private void strings() throws CharacterCodingException {
            for (int i = number(); i > 0; i--) string();
        }
    }
}
