import type { CatalogEntry } from "svelte-a2ui";
import ExtensionHostAdapter from "@webxxxxx/webxui/adapter/ExtensionHostAdapter.svelte";
import ColumnAdapter from "@webxxxxx/webxui/adapter/ColumnAdapter.svelte";
import RowAdapter from "@webxxxxx/webxui/adapter/RowAdapter.svelte";
import TextAdapter from "@webxxxxx/webxui/adapter/TextAdapter.svelte";
import TranscriptAdapter from "@webxxxxx/webxui/adapter/TranscriptAdapter.svelte";
import ApprovalListAdapter from "@webxxxxx/webxui/adapter/ApprovalListAdapter.svelte";
import PanelDockAdapter from "@webxxxxx/webxui/adapter/PanelDockAdapter.svelte";
import ComposerAdapter from "@webxxxxx/webxui/adapter/ComposerAdapter.svelte";
import FilePreviewAdapter from "@webxxxxx/webxui/adapter/FilePreviewAdapter.svelte";
import PanelHostAdapter from "@webxxxxx/webxui/adapter/PanelHostAdapter.svelte";
import CardAdapter from "@webxxxxx/webxui/adapter/CardAdapter.svelte";
import TextFieldAdapter from "@webxxxxx/webxui/adapter/TextFieldAdapter.svelte";
import ButtonAdapter from "@webxxxxx/webxui/adapter/ButtonAdapter.svelte";
import SwitchAdapter from "@webxxxxx/webxui/adapter/SwitchAdapter.svelte";

export type AdapterModule = { readonly default: CatalogEntry["component"] };
const moduleOf = (component: CatalogEntry["component"]): (() => Promise<AdapterModule>) =>
  async () => ({ default: component });

export const ADAPTER_LOADERS: Record<string, () => Promise<AdapterModule>> = {
  ExtensionHost: moduleOf(ExtensionHostAdapter),
  Column: moduleOf(ColumnAdapter),
  Row: moduleOf(RowAdapter),
  Text: moduleOf(TextAdapter),
  Transcript: moduleOf(TranscriptAdapter),
  ApprovalList: moduleOf(ApprovalListAdapter),
  PanelDock: moduleOf(PanelDockAdapter),
  Composer: moduleOf(ComposerAdapter),
  FilePreview: moduleOf(FilePreviewAdapter),
  PanelHost: moduleOf(PanelHostAdapter),
  Card: moduleOf(CardAdapter),
  TextField: moduleOf(TextFieldAdapter),
  Button: moduleOf(ButtonAdapter),
  Switch: moduleOf(SwitchAdapter),
};
