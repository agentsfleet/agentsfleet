import {expect, it, vi} from "vitest";
import {FIXTURE_KEY} from "./e2e/acceptance/fixtures/constants";
import {findRunFor, readTerminalTurn} from "./e2e/acceptance/fixtures/execution";

const get = vi.hoisted(() => vi.fn());
vi.mock("./e2e/acceptance/fixtures/api-client", () => ({clientFor: () => ({get})}));

it.each([null, "parent-run-turn"])("follows the accepted message while a newer fleet reply finishes (folded into %s)", async foldedInto => {
  const receipt = {turn_id: "customer-message", folded_into_turn_id: foldedInto};
  const customer = {turn_id: receipt.turn_id, actor: "steer:customer", event_type: "chat", status: "processed"};
  const newer = {fleet_id: "queen", turn_id: "busy-replied", outcome: "completed"};
  const runs = [newer, {fleet_id: "queen", turn_id: foldedInto ?? customer.turn_id, outcome: "running"}];
  get.mockResolvedValueOnce({items: [{id: "runner", host_id: "host"}]})
    .mockResolvedValueOnce({items: runs});
  expect(await findRunFor("queen", receipt)).toMatchObject({outcome: "running"});

  const detail = "/v1/workspaces/workspace/fleets/queen/turns/customer-message";
  get.mockResolvedValueOnce({...customer, status: "received"});
  expect(await readTerminalTurn(FIXTURE_KEY.regular, "workspace", "queen", receipt)).toBeNull();
  expect(get).toHaveBeenLastCalledWith(detail);
  get.mockResolvedValueOnce(customer);
  expect(await readTerminalTurn(FIXTURE_KEY.regular, "workspace", "queen", receipt)).toEqual(customer);
  expect(get).toHaveBeenLastCalledWith(detail);
});
