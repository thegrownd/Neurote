import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertCircle,
  Building2,
  FolderKanban,
  Plus,
  UserPlus,
  Users,
} from "lucide-react";
import {
  ApiRequestError,
  createOrganization,
  createProject,
  createUser,
  listOrganizations,
  listProjects,
  listUsers,
  upsertOrganizationMember,
} from "@/lib/api";
import { useAuth } from "@/lib/auth-context";
import type { Role } from "@/lib/schemas";
import { formatTimestamp } from "@/lib/utils";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";

export function TeamPage() {
  const { principal, hasPermission } = useAuth();
  const queryClient = useQueryClient();

  const canReadUsers = hasPermission("users:read");
  const canWriteUsers = hasPermission("users:write");
  const canWriteOrgs = hasPermission("organizations:write");
  const canWriteProjects = hasPermission("projects:write");
  const isSystemAdmin = principal?.role === "system_admin";

  const { data: orgs = [] } = useQuery({
    queryKey: ["admin", "organizations"],
    queryFn: listOrganizations,
    enabled: hasPermission("organizations:read"),
  });

  const { data: projects = [] } = useQuery({
    queryKey: ["admin", "projects"],
    queryFn: listProjects,
    enabled: hasPermission("projects:read"),
  });

  const { data: users = [] } = useQuery({
    queryKey: ["admin", "users"],
    queryFn: listUsers,
    enabled: canReadUsers,
  });

  const [orgModal, setOrgModal] = useState(false);
  const [projModal, setProjModal] = useState(false);
  const [userModal, setUserModal] = useState(false);
  const [memberModal, setMemberModal] = useState(false);
  const [modalError, setModalError] = useState<string | null>(null);

  // Forms
  const [orgName, setOrgName] = useState("");
  const [orgSlug, setOrgSlug] = useState("");
  const [projOrgId, setProjOrgId] = useState("");
  const [projName, setProjName] = useState("");
  const [projSlug, setProjSlug] = useState("");

  const [userEmail, setUserEmail] = useState("");
  const [userPassword, setUserPassword] = useState("");
  const [userDisplayName, setUserDisplayName] = useState("");
  const [userIsSysAdmin, setUserIsSysAdmin] = useState(false);
  const [userOrgId, setUserOrgId] = useState("");
  const [userRole, setUserRole] = useState<Role>("developer");

  const [memOrgId, setMemOrgId] = useState("");
  const [memUserId, setMemUserId] = useState("");
  const [memRole, setMemRole] = useState<Role>("developer");

  const createOrgMutation = useMutation({
    mutationFn: () =>
      createOrganization({ name: orgName.trim(), slug: orgSlug.trim() }),
    onSuccess: async () => {
      setOrgModal(false);
      setOrgName("");
      setOrgSlug("");
      setModalError(null);
      await queryClient.invalidateQueries({ queryKey: ["admin", "organizations"] });
    },
    onError: (err) => {
      setModalError(
        err instanceof ApiRequestError ? err.message : "Gagal membuat organisasi.",
      );
    },
  });

  const createProjMutation = useMutation({
    mutationFn: () =>
      createProject({
        organization_id: projOrgId,
        name: projName.trim(),
        slug: projSlug.trim(),
      }),
    onSuccess: async () => {
      setProjModal(false);
      setProjName("");
      setProjSlug("");
      setModalError(null);
      await queryClient.invalidateQueries({ queryKey: ["admin", "projects"] });
    },
    onError: (err) => {
      setModalError(
        err instanceof ApiRequestError ? err.message : "Gagal membuat proyek.",
      );
    },
  });

  const createUserMutation = useMutation({
    mutationFn: () =>
      createUser({
        email: userEmail.trim(),
        password: userPassword,
        display_name: userDisplayName.trim(),
        is_system_admin: isSystemAdmin ? userIsSysAdmin : false,
        organization_id: userOrgId || undefined,
        role: userOrgId ? userRole : undefined,
      }),
    onSuccess: async () => {
      setUserModal(false);
      setUserEmail("");
      setUserPassword("");
      setUserDisplayName("");
      setUserIsSysAdmin(false);
      setModalError(null);
      await queryClient.invalidateQueries({ queryKey: ["admin", "users"] });
    },
    onError: (err) => {
      setModalError(
        err instanceof ApiRequestError ? err.message : "Gagal membuat pengguna.",
      );
    },
  });

  const upsertMemberMutation = useMutation({
    mutationFn: () =>
      upsertOrganizationMember(memOrgId, { user_id: memUserId, role: memRole }),
    onSuccess: async () => {
      setMemberModal(false);
      setModalError(null);
      await queryClient.invalidateQueries({ queryKey: ["admin", "users"] });
    },
    onError: (err) => {
      setModalError(
        err instanceof ApiRequestError
          ? err.message
          : "Gagal memperbarui peran anggota.",
      );
    },
  });

  const slugify = (text: string) =>
    text
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-+|-+$/g, "");

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div>
          <h1 className="text-2xl font-bold tracking-tight">
            Team, Workspaces &amp; RBAC
          </h1>
          <p className="text-sm text-muted-foreground">
            Kelola Organisasi, Proyek, Akun Pengguna, dan peran RBAC langsung
            dari aplikasi (isolasi antar organisasi ditegakkan di backend).
          </p>
        </div>
      </div>

      <Tabs defaultValue="users" className="w-full">
        <TabsList>
          <TabsTrigger value="users">
            <Users className="mr-1.5 h-3.5 w-3.5" />
            Users &amp; RBAC ({users.length})
          </TabsTrigger>
          <TabsTrigger value="organizations">
            <Building2 className="mr-1.5 h-3.5 w-3.5" />
            Organizations ({orgs.length})
          </TabsTrigger>
          <TabsTrigger value="projects">
            <FolderKanban className="mr-1.5 h-3.5 w-3.5" />
            Projects ({projects.length})
          </TabsTrigger>
        </TabsList>

        <TabsContent value="users" className="mt-4">
          <Card>
            <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-2">
              <div>
                <CardTitle className="text-base">Pengguna &amp; Akses</CardTitle>
                <CardDescription>
                  Password di-hash Argon2id dan tidak pernah ditampilkan kembali.
                </CardDescription>
              </div>
              {canWriteUsers && (
                <div className="flex gap-2">
                  <Button
                    size="sm"
                    variant="outline"
                    onClick={() => {
                      setMemOrgId(orgs[0]?.id ?? "");
                      setMemUserId(users[0]?.id ?? "");
                      setModalError(null);
                      setMemberModal(true);
                    }}
                    disabled={orgs.length === 0 || users.length === 0}
                  >
                    Atur Peran Org
                  </Button>
                  <Button
                    size="sm"
                    onClick={() => {
                      setUserOrgId(orgs[0]?.id ?? "");
                      setModalError(null);
                      setUserModal(true);
                    }}
                  >
                    <UserPlus className="h-4 w-4" />
                    Tambah User
                  </Button>
                </div>
              )}
            </CardHeader>
            <CardContent>
              {!canReadUsers ? (
                <p className="py-8 text-center text-sm text-muted-foreground">
                  Akun Anda tidak memiliki izin melihat daftar pengguna.
                </p>
              ) : users.length === 0 ? (
                <p className="py-8 text-center text-sm text-muted-foreground">
                  Belum ada pengguna terdaftar.
                </p>
              ) : (
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Nama</TableHead>
                      <TableHead>Email</TableHead>
                      <TableHead>Hak Akses</TableHead>
                      <TableHead>Status</TableHead>
                      <TableHead>Dibuat</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {users.map((u) => (
                      <TableRow key={u.id}>
                        <TableCell className="font-medium">
                          {u.display_name}
                        </TableCell>
                        <TableCell className="font-mono text-xs">
                          {u.email}
                        </TableCell>
                        <TableCell>
                          {u.is_system_admin ? (
                            <Badge variant="info">System Admin</Badge>
                          ) : (
                            <Badge variant="secondary">Org Member</Badge>
                          )}
                        </TableCell>
                        <TableCell>
                          <Badge
                            variant={
                              u.status === "active" ? "success" : "outline"
                            }
                          >
                            {u.status}
                          </Badge>
                        </TableCell>
                        <TableCell className="text-xs text-muted-foreground">
                          {formatTimestamp(u.created_at)}
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              )}
            </CardContent>
          </Card>
        </TabsContent>

        <TabsContent value="organizations" className="mt-4">
          <Card>
            <CardHeader className="flex flex-row items-center justify-between">
              <div>
                <CardTitle className="text-base">Organisasi</CardTitle>
                <CardDescription>
                  Batas isolasi tenant untuk proyek, API keys, dan laporan biaya.
                </CardDescription>
              </div>
              {canWriteOrgs && (
                <Button
                  size="sm"
                  onClick={() => {
                    setModalError(null);
                    setOrgModal(true);
                  }}
                >
                  <Plus className="h-4 w-4" />
                  Organisasi Baru
                </Button>
              )}
            </CardHeader>
            <CardContent>
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>Nama</TableHead>
                    <TableHead>Slug</TableHead>
                    <TableHead>Status</TableHead>
                    <TableHead>Dibuat</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {orgs.map((o) => (
                    <TableRow key={o.id}>
                      <TableCell className="font-medium">{o.name}</TableCell>
                      <TableCell className="font-mono text-xs">
                        {o.slug}
                      </TableCell>
                      <TableCell>
                        <Badge variant="success">{o.status}</Badge>
                      </TableCell>
                      <TableCell className="text-xs text-muted-foreground">
                        {formatTimestamp(o.created_at)}
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </CardContent>
          </Card>
        </TabsContent>

        <TabsContent value="projects" className="mt-4">
          <Card>
            <CardHeader className="flex flex-row items-center justify-between">
              <div>
                <CardTitle className="text-base">Proyek</CardTitle>
                <CardDescription>
                  Kelompokkan Virtual API Keys dan Routing Policies per aplikasi.
                </CardDescription>
              </div>
              {canWriteProjects && (
                <Button
                  size="sm"
                  onClick={() => {
                    setProjOrgId(orgs[0]?.id ?? "");
                    setModalError(null);
                    setProjModal(true);
                  }}
                  disabled={orgs.length === 0}
                >
                  <Plus className="h-4 w-4" />
                  Proyek Baru
                </Button>
              )}
            </CardHeader>
            <CardContent>
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>Nama Proyek</TableHead>
                    <TableHead>Slug</TableHead>
                    <TableHead>Organisasi</TableHead>
                    <TableHead>Status</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {projects.map((p) => {
                    const org = orgs.find((o) => o.id === p.organization_id);
                    return (
                      <TableRow key={p.id}>
                        <TableCell className="font-medium">{p.name}</TableCell>
                        <TableCell className="font-mono text-xs">
                          {p.slug}
                        </TableCell>
                        <TableCell className="text-xs">
                          {org?.name ?? p.organization_id.slice(0, 8)}
                        </TableCell>
                        <TableCell>
                          <Badge variant="success">{p.status}</Badge>
                        </TableCell>
                      </TableRow>
                    );
                  })}
                </TableBody>
              </Table>
            </CardContent>
          </Card>
        </TabsContent>
      </Tabs>

      {/* Create Organization Dialog */}
      <Dialog open={orgModal} onOpenChange={setOrgModal}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Buat Organisasi Baru</DialogTitle>
            <DialogDescription>
              Tenant terpisah untuk tim atau pelanggan baru.
            </DialogDescription>
          </DialogHeader>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              createOrgMutation.mutate();
            }}
            className="space-y-4"
          >
            {modalError && (
              <Alert variant="destructive">
                <AlertCircle className="h-4 w-4" />
                <AlertTitle>Gagal</AlertTitle>
                <AlertDescription>{modalError}</AlertDescription>
              </Alert>
            )}
            <div className="space-y-1.5">
              <Label>Nama Organisasi</Label>
              <Input
                value={orgName}
                onChange={(e) => {
                  setOrgName(e.target.value);
                  if (!orgSlug) setOrgSlug(slugify(e.target.value));
                }}
                placeholder="Acme AI Labs"
                required
              />
            </div>
            <div className="space-y-1.5">
              <Label>Slug</Label>
              <Input
                value={orgSlug}
                onChange={(e) => setOrgSlug(e.target.value)}
                placeholder="acme-ai-labs"
                required
              />
            </div>
            <DialogFooter>
              <Button
                type="button"
                variant="outline"
                onClick={() => setOrgModal(false)}
              >
                Batal
              </Button>
              <Button type="submit" disabled={createOrgMutation.isPending}>
                Simpan
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>

      {/* Create Project Dialog */}
      <Dialog open={projModal} onOpenChange={setProjModal}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Buat Proyek Baru</DialogTitle>
          </DialogHeader>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              createProjMutation.mutate();
            }}
            className="space-y-4"
          >
            {modalError && (
              <Alert variant="destructive">
                <AlertCircle className="h-4 w-4" />
                <AlertDescription>{modalError}</AlertDescription>
              </Alert>
            )}
            <div className="space-y-1.5">
              <Label>Organisasi</Label>
              <select
                className="h-9 w-full rounded-md border border-input bg-background px-2.5 text-xs"
                value={projOrgId}
                onChange={(e) => setProjOrgId(e.target.value)}
                required
              >
                {orgs.map((o) => (
                  <option key={o.id} value={o.id}>
                    {o.name}
                  </option>
                ))}
              </select>
            </div>
            <div className="space-y-1.5">
              <Label>Nama Proyek</Label>
              <Input
                value={projName}
                onChange={(e) => {
                  setProjName(e.target.value);
                  if (!projSlug) setProjSlug(slugify(e.target.value));
                }}
                placeholder="Customer Support Bot"
                required
              />
            </div>
            <div className="space-y-1.5">
              <Label>Slug</Label>
              <Input
                value={projSlug}
                onChange={(e) => setProjSlug(e.target.value)}
                placeholder="customer-support-bot"
                required
              />
            </div>
            <DialogFooter>
              <Button
                type="button"
                variant="outline"
                onClick={() => setProjModal(false)}
              >
                Batal
              </Button>
              <Button type="submit" disabled={createProjMutation.isPending}>
                Simpan
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>

      {/* Create User Dialog */}
      <Dialog open={userModal} onOpenChange={setUserModal}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Tambah Pengguna Baru</DialogTitle>
          </DialogHeader>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              createUserMutation.mutate();
            }}
            className="space-y-4"
          >
            {modalError && (
              <Alert variant="destructive">
                <AlertCircle className="h-4 w-4" />
                <AlertDescription>{modalError}</AlertDescription>
              </Alert>
            )}
            <div className="space-y-1.5">
              <Label>Nama Lengkap</Label>
              <Input
                value={userDisplayName}
                onChange={(e) => setUserDisplayName(e.target.value)}
                placeholder="Budi Santoso"
                required
              />
            </div>
            <div className="space-y-1.5">
              <Label>Email</Label>
              <Input
                type="email"
                value={userEmail}
                onChange={(e) => setUserEmail(e.target.value)}
                placeholder="budi@company.com"
                required
              />
            </div>
            <div className="space-y-1.5">
              <Label>Password (min. 8 karakter)</Label>
              <Input
                type="password"
                minLength={8}
                value={userPassword}
                onChange={(e) => setUserPassword(e.target.value)}
                required
              />
            </div>
            {isSystemAdmin && (
              <div className="flex items-center justify-between rounded-md border border-border/70 p-2.5">
                <Label className="text-xs">Jadikan System Administrator</Label>
                <Switch
                  checked={userIsSysAdmin}
                  onCheckedChange={setUserIsSysAdmin}
                />
              </div>
            )}
            {!userIsSysAdmin && orgs.length > 0 && (
              <div className="grid gap-3 sm:grid-cols-2">
                <div className="space-y-1">
                  <Label className="text-xs">Organisasi</Label>
                  <select
                    className="h-9 w-full rounded-md border border-input bg-background px-2 text-xs"
                    value={userOrgId}
                    onChange={(e) => setUserOrgId(e.target.value)}
                  >
                    {orgs.map((o) => (
                      <option key={o.id} value={o.id}>
                        {o.name}
                      </option>
                    ))}
                  </select>
                </div>
                <div className="space-y-1">
                  <Label className="text-xs">Peran RBAC</Label>
                  <select
                    className="h-9 w-full rounded-md border border-input bg-background px-2 text-xs"
                    value={userRole}
                    onChange={(e) => setUserRole(e.target.value as Role)}
                  >
                    <option value="org_admin">Org Admin</option>
                    <option value="developer">Developer</option>
                    <option value="viewer">Viewer (Read-Only)</option>
                  </select>
                </div>
              </div>
            )}
            <DialogFooter>
              <Button
                type="button"
                variant="outline"
                onClick={() => setUserModal(false)}
              >
                Batal
              </Button>
              <Button type="submit" disabled={createUserMutation.isPending}>
                Simpan User
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>

      {/* Upsert Member Role Dialog */}
      <Dialog open={memberModal} onOpenChange={setMemberModal}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Atur Peran Anggota Organisasi</DialogTitle>
          </DialogHeader>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              upsertMemberMutation.mutate();
            }}
            className="space-y-4"
          >
            {modalError && (
              <Alert variant="destructive">
                <AlertCircle className="h-4 w-4" />
                <AlertDescription>{modalError}</AlertDescription>
              </Alert>
            )}
            <div className="space-y-1.5">
              <Label>Organisasi</Label>
              <select
                className="h-9 w-full rounded-md border border-input bg-background px-2 text-xs"
                value={memOrgId}
                onChange={(e) => setMemOrgId(e.target.value)}
              >
                {orgs.map((o) => (
                  <option key={o.id} value={o.id}>
                    {o.name}
                  </option>
                ))}
              </select>
            </div>
            <div className="space-y-1.5">
              <Label>Pengguna</Label>
              <select
                className="h-9 w-full rounded-md border border-input bg-background px-2 text-xs"
                value={memUserId}
                onChange={(e) => setMemUserId(e.target.value)}
              >
                {users.map((u) => (
                  <option key={u.id} value={u.id}>
                    {u.display_name} ({u.email})
                  </option>
                ))}
              </select>
            </div>
            <div className="space-y-1.5">
              <Label>Peran RBAC</Label>
              <select
                className="h-9 w-full rounded-md border border-input bg-background px-2 text-xs"
                value={memRole}
                onChange={(e) => setMemRole(e.target.value as Role)}
              >
                <option value="org_admin">Org Admin</option>
                <option value="developer">Developer</option>
                <option value="viewer">Viewer (Read-Only)</option>
              </select>
            </div>
            <DialogFooter>
              <Button
                type="button"
                variant="outline"
                onClick={() => setMemberModal(false)}
              >
                Batal
              </Button>
              <Button type="submit" disabled={upsertMemberMutation.isPending}>
                Simpan Peran
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>
    </div>
  );
}
