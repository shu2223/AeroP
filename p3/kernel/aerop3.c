// SPDX-License-Identifier: GPL-2.0-only
/* AeroP/3, Linux 6.12 and 7.0. One private file descriptor owns one link.
 * The control plane installs fresh traffic keys. No TLS or private identity
 * keys enter this module. All integers in the local ABI are big endian.
 */
#include <crypto/aead.h>
#include <linux/capability.h>
#include <linux/etherdevice.h>
#include <linux/miscdevice.h>
#include <linux/module.h>
#include <linux/netdevice.h>
#include <linux/if_arp.h>
#include <linux/nsproxy.h>
#include <linux/unaligned.h>
#include <net/dst_cache.h>
#include <net/gro_cells.h>
#include <net/udp_tunnel.h>

/* Optional bounded RX pipeline. It never waits for a batch to fill. */
static bool parallel_rx = true;
module_param(parallel_rx, bool, 0444);
MODULE_PARM_DESC(parallel_rx, "Dispatch bulk receive bursts to another CPU");
static bool adaptive_rx = true;
module_param(adaptive_rx, bool, 0444);
MODULE_PARM_DESC(adaptive_rx, "Avoid cross-CPU handoff during concurrent bulk transmission");
static unsigned int batch = 16;
module_param(batch, uint, 0444);
MODULE_PARM_DESC(batch, "Maximum TCP segments per transmit burst (1..32, 1 disables GSO)");
static bool fast_rx = true;
module_param(fast_rx, bool, 0444);
MODULE_PARM_DESC(fast_rx, "Skip GRO scheduling for short inner packets");
static bool udp_batch;
module_param(udp_batch, bool, 0444);
MODULE_PARM_DESC(udp_batch, "Send a TCP burst as individually sealed UDP segments");
static unsigned int rx_depth = 64;
module_param(rx_depth, uint, 0444);
MODULE_PARM_DESC(rx_depth, "Bound queued bulk packets per link (16..128)");

#define LIMIT (1ULL << 26)
#define WINDOW 4096
#define HEAD 16
#define EXTRA 32

struct config {
	u8 magic[4];
	__be32 epoch;
	__be32 local, remote;
	__be16 sport, dport;
	u8 local4[4], remote4[4], local6[16], remote6[16];
	char name[IFNAMSIZ];
	__be16 mtu;
	u8 tx[36], rx[36];
} __packed;

struct epoch {
	struct crypto_aead *tx, *rx;
	u8 tx_salt[4], rx_salt[4];
	__be32 id;
	atomic64_t counter;
	spinlock_t lock;
	u64 high;
	unsigned long expires;
	u32 seen[WINDOW];
};

struct link {
	struct net_device *dev;
	struct socket *sock;
	struct gro_cells gro;
	struct dst_cache route;
	struct work_struct work;
	struct sk_buff_head pending;
	unsigned long last_bulk;
	unsigned long last_tx_bulk;
	bool closing;
	struct config cfg; /* key fields always zero */
	struct epoch __rcu *slot[2];
	struct epoch __rcu *active;
};

struct owner {
	struct mutex lock;
	struct link *link;
};

static void destroy_epoch(struct epoch *e)
{
	if (!e)
		return;
	if (!IS_ERR_OR_NULL(e->tx))
		crypto_free_aead(e->tx);
	if (!IS_ERR_OR_NULL(e->rx))
		crypto_free_aead(e->rx);
	memzero_explicit(e, sizeof(*e));
	kvfree(e);
}

static struct crypto_aead *new_aead(u8 suite, const u8 *key)
{
	const char *name = suite == 1 ? "gcm(aes)" : "rfc7539(chacha20,poly1305)";
	struct crypto_aead *a = crypto_alloc_aead(name, 0, CRYPTO_ALG_ASYNC);
	if (IS_ERR(a))
		return a;
	if (crypto_aead_ivsize(a) != 12 || crypto_aead_setkey(a, key, 32) ||
	    crypto_aead_setauthsize(a, 16)) {
		crypto_free_aead(a);
		return ERR_PTR(-EINVAL);
	}
	return a;
}

/* Synchronous providers only. The skb is writable, linear and not shared. */
static int crypt_frame(struct epoch *e, u8 *p, size_t len, bool tx)
{
	struct crypto_aead *tfm = tx ? e->tx : e->rx;
	/* Synchronous requests are short-lived. Use a bounded, aligned local
	 * buffer for common providers and keep a fallback for bigger contexts.
	 */
	u8 storage[512] CRYPTO_MINALIGN_ATTR;
	unsigned int size = sizeof(struct aead_request) + crypto_aead_reqsize(tfm);
	struct aead_request *req;
	struct scatterlist sg;
	u8 iv[12];
	int ret;

	if (size <= sizeof(storage)) {
		req = (struct aead_request *)storage;
		aead_request_set_tfm(req, tfm);
	} else {
		req = aead_request_alloc(tfm, GFP_ATOMIC);
		if (!req)
			return -ENOMEM;
	}
	memcpy(iv, tx ? e->tx_salt : e->rx_salt, 4);
	memcpy(iv + 4, p + 8, 8);
	sg_init_one(&sg, p, len);
	aead_request_set_callback(req, 0, NULL, NULL);
	aead_request_set_ad(req, HEAD);
	aead_request_set_crypt(req, &sg, &sg, len - (tx ? EXTRA : HEAD), iv);
	ret = tx ? crypto_aead_encrypt(req) : crypto_aead_decrypt(req);
	if (size <= sizeof(storage))
		memzero_explicit(storage, size);
	else
		aead_request_free(req);
	return ret;
}

static __be16 inner(struct link *l, const u8 *p, int n, bool tx)
{
	struct config *c = &l->cfg;
	if (n < 20 || n > ntohs(c->mtu))
		return 0;
	if (p[0] >> 4 == 4 && (p[0] & 15) >= 5 && (p[0] & 15) * 4 <= n &&
	    get_unaligned_be16(p + 2) == n &&
	    !memcmp(p + 12, tx ? c->local4 : c->remote4, 4) &&
	    !memcmp(p + 16, tx ? c->remote4 : c->local4, 4))
		return htons(ETH_P_IP);
	if (p[0] >> 4 == 6 && n >= 40 && get_unaligned_be16(p + 4) + 40 == n &&
	    !memcmp(p + 8, tx ? c->local6 : c->remote6, 16) &&
	    !memcmp(p + 24, tx ? c->remote6 : c->local6, 16))
		return htons(ETH_P_IPV6);
	return 0;
}

static struct rtable *lookup_route(struct link *l, unsigned int n)
{
	struct config *c = &l->cfg;
	struct rtable *rt;
	struct flowi4 fl = {
		.saddr = c->local, .daddr = c->remote, .flowi4_proto = IPPROTO_UDP,
		.fl4_sport = c->sport, .fl4_dport = c->dport,
	};
	struct net_device *dev = l->dev;
	/* The fixed endpoint and mark never vary across packets on this link.
	 * ndo_start_xmit runs with BH disabled, as required by dst_cache.
	 */
	rt = dst_cache_get_ip4(&l->route, &fl.saddr);
	if (!rt) {
		rt = ip_route_output_key(dev_net(dev), &fl);
		if (IS_ERR(rt))
			return NULL;
		if (rt->dst.dev != dev)
			dst_cache_set_ip4(&l->route, &rt->dst, c->local);
	}
	if (rt->dst.dev == dev || n + 60 > dst_mtu(&rt->dst)) {
		ip_rt_put(rt);
		return NULL;
	}
	return rt;
}

static void emit(struct link *l, struct rtable *rt, struct sk_buff *skb)
{
	struct config *c = &l->cfg;

	udp_tunnel_xmit_skb(rt, l->sock->sk, skb, c->local, c->remote, 0, 64,
			    htons(IP_DF), c->sport, c->dport, false, false
#ifdef AP3_UDP_IPCB_FLAGS
			    , 0
#endif
			    );
}

/* Both paths use the same per-epoch counter, including fallback on allocation
 * failure. Never infer sequence reservations from gso_segs.
 */
static bool seal(struct link *l, struct epoch *e, u8 *p, int n)
{
	u64 seq = atomic64_inc_return(&e->counter);

	if (seq > LIMIT)
		return false;
	memcpy(p, l->cfg.magic, 4);
	memcpy(p + 4, &e->id, 4);
	put_unaligned_be64(seq, p + 8);
	return !crypt_frame(e, p, n + EXTRA, true);
}

static void send_one(struct sk_buff *skb, struct net_device *dev, struct epoch *e)
{
	struct link *l = netdev_priv(dev);
	struct rtable *rt;
	int n = skb->len, head, tail;
	u8 *p;

	if (n > dev->mtu || skb_is_gso(skb) || skb_linearize_cow(skb) ||
	    !inner(l, skb->data, n, true))
		goto drop;
	if (skb->ip_summed == CHECKSUM_PARTIAL && skb_checksum_help(skb))
		goto drop;
	rt = lookup_route(l, n);
	if (!rt)
		goto drop;
	head = max_t(int, 0, (int)LL_RESERVED_SPACE(rt->dst.dev) + 44 - (int)skb_headroom(skb));
	tail = max(0, 16 - skb_tailroom(skb));
	if ((head || tail) && pskb_expand_head(skb, head, tail, GFP_ATOMIC))
		goto release;
	p = skb_push(skb, HEAD);
	skb_put(skb, 16);
	if (!seal(l, e, p, n))
		goto release;
	skb_scrub_packet(skb, true);
	skb->ip_summed = CHECKSUM_NONE;
	skb->encapsulation = 0;
	skb_clear_hash(skb);
	skb_reset_inner_headers(skb);
	dev_sw_netstats_tx_add(dev, 1, n);
	emit(l, rt, skb);
	return;
release:
	ip_rt_put(rt);
drop:
	DEV_STATS_INC(dev, tx_dropped);
	kfree_skb(skb);
}

/* Input remains untouched. On failure the caller may process each original
 * segment separately. The wire format is independent of UDP offload.
 */
static bool send_batch(struct link *l, struct epoch *e, struct sk_buff *list)
{
	struct sk_buff *s, *out;
	struct rtable *rt;
	unsigned int total = 0, count = 0, head;
	u8 *p;

	if (!list->next)
		return false;
	for (s = list; s; s = s->next) {
		if (++count > batch || s->len > list->len || s->len > l->dev->mtu ||
		    (s->next && s->len != list->len) || skb_is_gso(s) ||
		    skb_is_nonlinear(s) || s->ip_summed == CHECKSUM_PARTIAL ||
		    !inner(l, s->data, s->len, true))
			return false;
		total += s->len + EXTRA;
	}
	if (total > 32768)
		return false;
	rt = lookup_route(l, list->len);
	if (!rt)
		return false;
	head = LL_RESERVED_SPACE(rt->dst.dev) + 28;
	out = alloc_skb(head + total, GFP_ATOMIC | __GFP_NOWARN);
	if (!out)
		goto release;
	skb_reserve(out, head);
	for (s = list; s; s = s->next) {
		p = skb_put(out, s->len + EXTRA);
		memcpy(p + HEAD, s->data, s->len);
		if (!seal(l, e, p, s->len)) {
			kfree_skb(out);
			goto release;
		}
	}
	out->dev = l->dev;
	out->protocol = htons(ETH_P_IP);
	out->ip_summed = CHECKSUM_PARTIAL;
	out->csum_start = head - sizeof(struct udphdr);
	out->csum_offset = offsetof(struct udphdr, check);
	skb_shinfo(out)->gso_type = SKB_GSO_UDP_L4;
	skb_shinfo(out)->gso_size = list->len + EXTRA;
	skb_shinfo(out)->gso_segs = count;
	dev_sw_netstats_tx_add(l->dev, count, total - EXTRA * count);
	emit(l, rt, out);
	return true;
release:
	ip_rt_put(rt);
	return false;
}

static netdev_tx_t transmit(struct sk_buff *skb, struct net_device *dev)
{
	struct link *l = netdev_priv(dev);
	struct sk_buff *list, *seg, *next;
	struct epoch *e;

	rcu_read_lock();
	e = rcu_dereference(l->active);
	if (unlikely(!e || time_after_eq(jiffies, READ_ONCE(e->expires))))
		goto drop;
	/* A large TX request hints at duplex traffic for the next 8 ms.
	 * ACKs and short messages do not change the receive policy.
	 */
	if (adaptive_rx && parallel_rx && skb->len >= 768) {
		unsigned long now = jiffies;

		if (READ_ONCE(l->last_tx_bulk) != now)
			WRITE_ONCE(l->last_tx_bulk, now);
	}
	if (!skb_is_gso(skb)) {
		send_one(skb, dev, e);
		goto out;
	}
	/* Never wait to fill a batch. Only segment an existing aggregate. */
	skb_reset_mac_header(skb);
	list = skb_gso_segment(skb, 0);
	if (IS_ERR_OR_NULL(list))
		goto drop;
	consume_skb(skb);
	if (udp_batch && send_batch(l, e, list)) {
		skb_list_walk_safe(list, seg, next) {
			skb_mark_not_on_list(seg);
			consume_skb(seg);
		}
		goto out;
	}
	skb_list_walk_safe(list, seg, next) {
		skb_mark_not_on_list(seg);
		send_one(seg, dev, e);
	}
	goto out;
drop:
	DEV_STATS_INC(dev, tx_dropped);
	kfree_skb(skb);
out:
	rcu_read_unlock();
	return NETDEV_TX_OK;
}

static bool accept_seq(struct epoch *e, u64 n)
{
	u32 *slot = &e->seen[n % WINDOW];
	bool ok;

	spin_lock_bh(&e->lock);
	ok = n + WINDOW > e->high && *slot != n;
	if (ok) {
		e->high = max(e->high, n);
		*slot = n;
	}
	spin_unlock_bh(&e->lock);
	return ok;
}

/* Caller holds RCU and runs with bottom halves disabled. */
static void deliver(struct link *l, struct sk_buff *skb)
{
	struct epoch *e;
	u8 *p;
	u64 seq;
	u32 id;
	__be16 proto;

	if (skb_linearize_cow(skb))
		goto bad;
	skb_pull(skb, 8);
	p = skb->data;
	if (memcmp(p, l->cfg.magic, 4))
		goto bad;
	id = get_unaligned_be32(p + 4);
	seq = get_unaligned_be64(p + 8);
	e = rcu_dereference(l->slot[id & 1]);
	if (!e || e->id != htonl(id) || !seq || seq > LIMIT ||
	    time_after_eq(jiffies, READ_ONCE(e->expires)) ||
	    crypt_frame(e, p, skb->len, false) || !accept_seq(e, seq))
		goto bad;
	skb_pull(skb, HEAD);
	skb_trim(skb, skb->len - 16);
	proto = inner(l, skb->data, skb->len, false);
	if (!proto)
		goto bad;
	skb_scrub_packet(skb, true);
	skb_orphan(skb);
	skb_clear_hash(skb);
	skb->dev = l->dev;
	skb->protocol = proto;
	skb->ip_summed = CHECKSUM_NONE;
	skb->encapsulation = 0;
	skb->pkt_type = PACKET_HOST;
	skb_reset_mac_header(skb);
	skb_reset_network_header(skb);
	skb_reset_transport_header(skb);
	dev_sw_netstats_rx_add(l->dev, skb->len);
	if (fast_rx && skb->len <= 256)
		netif_rx(skb);
	else
		gro_cells_receive(&l->gro, skb);
	return;
bad:
	DEV_STATS_INC(l->dev, rx_dropped);
	kfree_skb(skb);
}

static void drain(struct work_struct *work)
{
	struct link *l = container_of(work, struct link, work);
	struct sk_buff *burst[16];
	int i, n;

	/* Limit work per critical section, including during continuous load. */
	for (;;) {
		rcu_read_lock_bh();
		spin_lock(&l->pending.lock);
		n = min_t(unsigned int, l->pending.qlen, ARRAY_SIZE(burst));
		for (i = 0; i < n; i++)
			burst[i] = __skb_dequeue(&l->pending);
		spin_unlock(&l->pending.lock);
		for (i = 0; i < n; i++)
			deliver(l, burst[i]);
		rcu_read_unlock_bh();
		if (n < ARRAY_SIZE(burst) || READ_ONCE(l->closing))
			return;
		cond_resched();
	}
}

static int receive(struct sock *sk, struct sk_buff *skb)
{
	struct link *l;
	unsigned long now, last;
	unsigned int cpu;

	rcu_read_lock_bh();
	l = rcu_dereference_sk_user_data(sk);
	if (!l || READ_ONCE(l->closing) || !netif_running(l->dev) ||
	    skb_is_gso(skb) || skb->len < 8 + EXTRA + 20 ||
	    skb->len > 8 + EXTRA + l->dev->mtu) {
		if (l)
			DEV_STATS_INC(l->dev, rx_dropped);
		kfree_skb(skb);
		goto out;
	}

	if (parallel_rx && skb->len >= 768) {
		now = jiffies;
		last = READ_ONCE(l->last_bulk);
		if (last != now)
			WRITE_ONCE(l->last_bulk, now);
		cpu = cpumask_any_but(cpu_online_mask, smp_processor_id());
		if (cpu < nr_cpu_ids && time_before_eq(now, last + msecs_to_jiffies(2)) &&
		    (!adaptive_rx || time_after(now, READ_ONCE(l->last_tx_bulk) +
							msecs_to_jiffies(8)))) {
			/* Release socket and routing metadata before crossing CPUs. */
			skb_orphan(skb);
			skb_dst_drop(skb);
			spin_lock(&l->pending.lock);
			if (l->pending.qlen < rx_depth) {
				bool wake = !l->pending.qlen;

				__skb_queue_tail(&l->pending, skb);
				spin_unlock(&l->pending.lock);
				if (wake)
					queue_work_on(cpu, system_wq, &l->work);
				goto out;
			}
			spin_unlock(&l->pending.lock);
			/* At capacity apply backpressure by doing work inline. */
		}
	}
	deliver(l, skb);
out:
	rcu_read_unlock_bh();
	return 0;
}

static const struct net_device_ops ops = {
	.ndo_start_xmit = transmit,
	.ndo_get_stats64 = dev_get_tstats64,
};

static void setup(struct net_device *dev)
{
	dev->netdev_ops = &ops;
	dev->type = ARPHRD_NONE;
	dev->flags = IFF_POINTOPOINT | IFF_NOARP;
	dev->priv_flags |= IFF_NO_QUEUE;
	dev->netns_immutable = true;
	dev->needed_headroom = LL_MAX_HEADER + 44;
	dev->needed_tailroom = 16;
	dev->pcpu_stat_type = NETDEV_PCPU_STAT_TSTATS;
	dev->lltx = true;
	if (batch > 1) {
		dev->features |= NETIF_F_SG | NETIF_F_HW_CSUM | NETIF_F_TSO | NETIF_F_TSO6;
		dev->gso_max_segs = min(batch, 32U);
	}
}
static int create_link(struct owner *o, struct config *c, struct epoch *e)
{
	struct net *net = current->nsproxy->net_ns;
	struct udp_port_cfg port = {
		.family = AF_INET, .local_ip.s_addr = c->local, .peer_ip.s_addr = c->remote,
		.local_udp_port = c->sport, .peer_udp_port = c->dport, .use_udp_checksums = 1,
	};
	struct udp_tunnel_sock_cfg udp = { .encap_type = 1, .encap_rcv = receive };
	struct net_device *dev;
	struct link *l;
	int err;

	if (!batch || batch > 32 || rx_depth < 16 || rx_depth > 128 ||
	    !c->local || !c->remote || !c->sport || !c->dport ||
	    ntohs(c->mtu) < 1280 || ntohs(c->mtu) > 9000 ||
	    c->name[IFNAMSIZ - 1] || !dev_valid_name(c->name) || strchr(c->name, '%'))
		return -EINVAL;
	dev = alloc_netdev(sizeof(*l), c->name, NET_NAME_USER, setup);
	if (!dev)
		return -ENOMEM;
	dev_net_set(dev, net);
	dev->mtu = dev->min_mtu = dev->max_mtu = ntohs(c->mtu);
	l = netdev_priv(dev);
	l->dev = dev;
	l->last_tx_bulk = jiffies - HZ;
	l->last_bulk = jiffies - HZ;
	skb_queue_head_init(&l->pending);
	INIT_WORK(&l->work, drain);
	memcpy(&l->cfg, c, offsetof(struct config, tx));
	RCU_INIT_POINTER(l->slot[1], e);
	RCU_INIT_POINTER(l->active, e);
	err = dst_cache_init(&l->route, GFP_KERNEL);
	if (err)
		goto free;
	err = gro_cells_init(&l->gro, dev);
	if (err)
		goto route;
	err = udp_sock_create(net, &port, &l->sock);
	if (err)
		goto gro;
	udp.sk_user_data = l;
	setup_udp_tunnel_sock(net, l->sock, &udp);
	err = register_netdev(dev);
	if (err) {
		udp_tunnel_sock_release(l->sock);
		goto gro;
	}
	o->link = l;
	get_net(net);
	return 0;
gro:
	gro_cells_destroy(&l->gro);
route:
	dst_cache_destroy(&l->route);
free:
	free_netdev(dev);
	return err;
}

#define locked(ptr) rcu_dereference_protected(ptr, lockdep_is_held(&o->lock))

static int install(struct owner *o, struct config *c)
{
	struct link *l = o->link;
	struct epoch *e, *old;
	u32 id = ntohl(c->epoch);
	int ret;

	if (memcmp(c->magic, "AP\003", 3) || (c->magic[3] != 1 && c->magic[3] != 2) ||
	    !id || !memcmp(c->tx, c->rx, 32))
		return -EINVAL;
	if (!l && id != 1)
		return -EINVAL;
	if (l && (id != ntohl(locked(l->active)->id) + 1 ||
		  memcmp(c->magic, l->cfg.magic, 4) ||
		  memcmp(&c->local, &l->cfg.local, offsetof(struct config, tx) - 8) ||
		  (locked(l->slot[id & 1]) && locked(l->slot[id & 1])->id == c->epoch)))
		return -EINVAL;
	e = kvzalloc(sizeof(*e), GFP_KERNEL);
	if (!e)
		return -ENOMEM;
	e->tx = new_aead(c->magic[3], c->tx);
	e->rx = new_aead(c->magic[3], c->rx);
	if (IS_ERR(e->tx) || IS_ERR(e->rx)) {
		ret = IS_ERR(e->tx) ? PTR_ERR(e->tx) : PTR_ERR(e->rx);
		goto fail;
	}
	e->expires = jiffies + 1800 * HZ;
	e->id = c->epoch;
	memcpy(e->tx_salt, c->tx + 32, 4);
	memcpy(e->rx_salt, c->rx + 32, 4);
	spin_lock_init(&e->lock);
	if (!l) {
		ret = create_link(o, c, e);
		if (ret)
			goto fail;
	} else {
		old = rcu_replace_pointer(l->slot[id & 1], e, lockdep_is_held(&o->lock));
		synchronize_net();
		destroy_epoch(old);
	}
	return 0;
fail:
	destroy_epoch(e);
	return ret;
}

static int activate(struct owner *o, u32 id)
{
	struct link *l = o->link;
	struct epoch *a, *e;

	if (!l || !id)
		return -EINVAL;
	a = locked(l->active);
	e = locked(l->slot[id & 1]);
	if (ntohl(a->id) + 1 != id || !e || ntohl(e->id) != id)
		return -EINVAL;
	if (time_after(a->expires, jiffies + 3 * HZ))
		WRITE_ONCE(a->expires, jiffies + 3 * HZ);
	rcu_assign_pointer(l->active, e);
	return 0;
}

static int control_open(struct inode *inode, struct file *f)
{
	struct owner *o;
	if (!capable(CAP_NET_ADMIN))
		return -EPERM;
	o = kzalloc(sizeof(*o), GFP_KERNEL);
	if (!o)
		return -ENOMEM;
	mutex_init(&o->lock);
	f->private_data = o;
	return nonseekable_open(inode, f);
}

static ssize_t control_write(struct file *f, const char __user *buf, size_t len, loff_t *off)
{
	struct owner *o = f->private_data;
	struct config c = {};
	int ret;

	if (!capable(CAP_NET_ADMIN))
		return -EPERM;
	if (len != sizeof(c) && len != 4)
		return -EINVAL;
	if (copy_from_user(&c, buf, len)) {
		memzero_explicit(&c, sizeof(c));
		return -EFAULT;
	}
	mutex_lock(&o->lock);
	ret = len == 4 ? activate(o, get_unaligned_be32(c.magic)) : install(o, &c);
	mutex_unlock(&o->lock);
	memzero_explicit(&c, sizeof(c));
	return ret ? ret : len;
}

static ssize_t control_read(struct file *f, char __user *buf, size_t len, loff_t *off)
{
	struct owner *o = f->private_data;
	__be64 count;
	if (len != 8)
		return -EINVAL;
	mutex_lock(&o->lock);
	count = cpu_to_be64(o->link ? atomic64_read(&locked(o->link->active)->counter) : 0);
	mutex_unlock(&o->lock);
	return copy_to_user(buf, &count, 8) ? -EFAULT : 8;
}

static int control_close(struct inode *inode, struct file *f)
{
	struct owner *o = f->private_data;
	struct link *l = o->link;
	if (l) {
		struct net *net = dev_net(l->dev);
		WRITE_ONCE(l->closing, true);
		synchronize_net();
		cancel_work_sync(&l->work);
		skb_queue_purge(&l->pending);
		unregister_netdev(l->dev);
		udp_tunnel_sock_release(l->sock);
		synchronize_net();
		gro_cells_destroy(&l->gro);
		dst_cache_destroy(&l->route);
		destroy_epoch(rcu_access_pointer(l->slot[0]));
		destroy_epoch(rcu_access_pointer(l->slot[1]));
		free_netdev(l->dev);
		put_net(net);
	}
	kfree(o);
	return 0;
}

static const struct file_operations control_ops = {
	.owner = THIS_MODULE,
	.open = control_open, .release = control_close,
	.read = control_read, .write = control_write,
};
static struct miscdevice control = {
	.minor = MISC_DYNAMIC_MINOR, .name = "aerop3", .fops = &control_ops, .mode = 0600,
};
module_misc_device(control);
MODULE_LICENSE("GPL");
MODULE_DESCRIPTION("AeroP/3 authenticated UDP IP link");
