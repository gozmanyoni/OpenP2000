/* openp2000-webui: the drive recorder's drives (drives.c). SPDX-License-Identifier: GPL-2.0
 * Copyright (C) 2026 Yoni Gozman */
#ifndef WEBUI_DRIVES_H
#define WEBUI_DRIVES_H
#include "util.h"
void drives_list(struct sb *o);
/* raw bytes into o: the summary, then the records from that second on; 0, or -1 for no such log */
int drives_log(struct sb *o, const char *id, int from);
/* all of them, and the timers' results; 0 on success */
int drives_delete(void);
#endif
